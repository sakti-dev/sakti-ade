//! Executable commands require *both* an owned process scope and an isolated
//! mount/network namespace. A chdir (or a scrubbed environment) is not a sandbox.
use super::super::super::ProcessTree;
use super::super::codemode::{roles::capabilities, supervisor::COMMAND_SCOPE};
use super::{
    Result, ToolError,
    paths::{self, PathPolicy},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs, io,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::watch,
    time::Instant,
};
use uuid::Uuid;

const CAP: usize = 2 * 1024 * 1024;
const PAGE: usize = 40 * 1024;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    command: String,
    cwd: Option<String>,
    timeout_ms: Option<u64>,
    project: Option<String>,
}
fn invalid() -> io::Error {
    io::Error::other("unsupported sandbox worktree or toolchain")
}
fn checked_path() -> io::Result<(Vec<PathBuf>, OsString)> {
    let store = Path::new("/nix/store");
    let bins: Vec<_> = std::env::split_paths(&std::env::var_os("PATH").ok_or_else(invalid)?)
        .filter(|p| p.is_absolute())
        .filter_map(|p| p.canonicalize().ok())
        .filter(|p| p.starts_with(store))
        .collect();
    let env = std::env::join_paths(&bins).map_err(|_| invalid())?;
    Ok((bins, env))
}
fn tool(bins: &[PathBuf], name: &str) -> io::Result<PathBuf> {
    bins.iter()
        .map(|p| p.join(name))
        .filter_map(|p| p.canonicalize().ok())
        .find(|p| {
            p.starts_with("/nix/store")
                && fs::metadata(p).is_ok_and(|m| {
                    m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0 && m.mode() & 0o111 != 0
                })
        })
        .ok_or_else(invalid)
}
// Reject aliases to host data, submounts, nested checkout metadata, and IPC
// endpoints. Symlinks themselves confer no additional namespace mounts.
fn tree_ok(root: &Path, active: &impl Fn() -> bool) -> io::Result<()> {
    let mut dirs = vec![root.to_path_buf()];
    let mut n = 0;
    while let Some(dir) = dirs.pop() {
        let anchor = paths::open_object(root, &dir)?;
        for entry in fs::read_dir(paths::fd_path(&anchor))? {
            n += 1;
            if n > 150_000 || !active() {
                return Err(invalid());
            }
            let entry = entry?;
            let name = entry.file_name();
            let path = dir.join(&name);
            let meta = fs::symlink_metadata(entry.path())?;
            if name == ".git" {
                if dir != root || !(meta.is_dir() || meta.is_file() && meta.nlink() == 1) {
                    return Err(invalid());
                }
                continue;
            }
            if meta.is_symlink() {
                continue;
            }
            let pinned = paths::open_object(root, &path)?.metadata()?;
            if meta.dev() != pinned.dev() || meta.ino() != pinned.ino() {
                return Err(invalid());
            }
            if pinned.is_dir() {
                dirs.push(path)
            } else if !pinned.is_file() || pinned.nlink() != 1 {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

pub(in super::super) fn sandbox(
    project: &Path,
    cwd: &Path,
    argv: &[OsString],
    marker: Option<&str>,
    read_only: bool,
    active: impl Fn() -> bool,
) -> io::Result<Command> {
    if project.canonicalize()? != project || !cwd.is_dir() {
        return Err(invalid());
    }
    let dir = cwd.canonicalize()?;
    let rel = paths::relative(dir.strip_prefix(project).map_err(|_| invalid())?)
        .map_err(|_| invalid())?;
    let pin = paths::open_object(project, project)?;
    tree_ok(project, &active)?;
    let again = paths::open_object(project, project)?.metadata()?;
    let meta = pin.metadata()?;
    if (again.dev(), again.ino()) != (meta.dev(), meta.ino()) {
        return Err(invalid());
    }
    let (bins, path) = checked_path()?;
    let shell = tool(&bins, "sh")?;
    let mut cmd = Command::new(tool(&bins, "bwrap")?);
    let fd = pin.as_raw_fd();
    cmd.env_clear()
        .current_dir("/")
        .args([
            "--unshare-all",
            "--unshare-user",
            "--disable-userns",
            "--die-with-parent",
            "--cap-drop",
            "ALL",
            "--clearenv",
            "--ro-bind",
            "/nix/store",
            "/nix/store",
            "--dev",
            "/dev",
            "--size",
            "67108864",
            "--tmpfs",
            "/tmp",
            "--dir",
            "/bin",
            "--symlink",
        ])
        .arg(&shell)
        .arg("/bin/sh")
        .args([
            "--setenv", "HOME", "/tmp", "--setenv", "TMPDIR", "/tmp", "--setenv", "PATH",
        ])
        .arg(&path)
        .args(["--setenv", "LANG", "C.UTF-8", "--setenv", "TERM", "dumb"])
        .arg(if read_only {
            "--ro-bind-fd"
        } else {
            "--bind-fd"
        })
        .arg(fd.to_string())
        .arg("/workspace");
    // Only known toolchain paths in the immutable store are safe to copy. Never
    // copy broad NIX_*, CARGO_*, NODE_* etc: these namespaces include secrets.
    for key in [
        "CC",
        "CXX",
        "GOROOT",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "RUSTC",
        "RUSTDOC",
        "CARGO",
        "PKG_CONFIG",
        "PYTHON",
    ] {
        if let Some(v) = std::env::var_os(key)
            .and_then(|v| Path::new(&v).canonicalize().ok())
            .filter(|v| v.starts_with("/nix/store"))
        {
            cmd.args(["--setenv", key]).arg(v);
        }
    }
    let git = fs::symlink_metadata(paths::fd_path(&pin).join(".git"))?;
    if git.is_dir() {
        cmd.args([
            "--tmpfs",
            "/workspace/.git",
            "--remount-ro",
            "/workspace/.git",
        ]);
    } else if git.is_file() && git.nlink() == 1 {
        cmd.args(["--ro-bind", "/dev/null", "/workspace/.git"]);
    } else {
        return Err(invalid());
    }
    cmd.arg("--chdir")
        .arg(Path::new("/workspace").join(rel))
        .arg("--")
        .arg(&shell);
    if let Some(id) = marker {
        // Marker precedes command execution; bwrap setup failure is not a shell exit code.
        cmd.args(["-c","IFS= read -r gate && [ \"$gate\" = go ] || exit 125; printf '%s\\n' \"$1\"; shift; exec \"$@\"", "sakti-shell",id]).arg(&shell);
    }
    cmd.args(argv);
    // SAFETY: only the child's FD_CLOEXEC flag is changed. Bubblewrap consumes
    // this fd with --bind-fd and compares the mounted inode after namespace setup.
    unsafe {
        cmd.pre_exec(move || {
            if libc::fcntl(pin.as_raw_fd(), libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(cmd)
}

async fn collect(mut input: impl AsyncRead + Unpin, out: Arc<Mutex<Vec<u8>>>) -> io::Result<()> {
    let mut buf = [0u8; 8192];
    loop {
        let n = input.read(&mut buf).await?;
        if n == 0 {
            return Ok(());
        }
        let mut o = out.lock().map_err(|_| invalid())?;
        if o.len().saturating_add(n) > CAP {
            return Err(io::Error::other("command output limit exceeded"));
        }
        o.extend_from_slice(&buf[..n]);
    }
}
pub(crate) async fn execute(
    root: &Path,
    policy: &PathPolicy,
    args: &Value,
    remaining: Duration,
    mut stop: watch::Receiver<bool>,
) -> Result<Value> {
    if !capabilities(policy.role).allow_bash || root != policy.host_data_dir {
        return Err("bash not granted".into());
    }
    let a: Args = serde_json::from_value(args.clone())
        .map_err(|_| ToolError::from("invalid bash arguments"))?;
    if a.command.trim().is_empty()
        || a.command.len() > 16 * 1024
        || a.command
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n'))
    {
        return Err("invalid command".into());
    }
    let mount = policy.project(a.project.as_deref())?.worktree_root.clone();
    let cwd = mount.join(paths::relative(Path::new(a.cwd.as_deref().unwrap_or(".")))?);
    let limit = remaining.min(Duration::from_millis(
        a.timeout_ms.unwrap_or(120_000).clamp(1000, 600000),
    ));
    let now = Instant::now();
    let deadline = now + limit;
    let id = Uuid::new_v4().to_string();
    if *stop.borrow() || limit.is_zero() {
        return Err("command stopped".into());
    }
    let root = root.to_owned();
    let r = root.clone();
    let marker = id.clone();
    let live = stop.clone();
    let tree = tokio::task::spawn_blocking(move || -> Result<_> {
        let argv = vec![OsString::from("-c"), OsString::from(a.command)];
        let cmd = sandbox(&mount, &cwd, &argv, Some(&marker), false, || {
            !*live.borrow() && Instant::now() < deadline
        })?;
        if *live.borrow() || Instant::now() >= deadline {
            return Err("command stopped".into());
        }
        // managed() can select its legacy PGID-only path and silences stderr;
        // only required_scope has independent drop cleanup and full tree proof.
        let tree = ProcessTree::required_scope(cmd, &r, Some(&marker))
            .map_err(|_| ToolError::from("required command scope unavailable"))?;
        Ok(tree)
    })
    .await
    .map_err(|_| ToolError::from("command launch interrupted"))??;
    let mut tree = tree;
    if tree.verify().is_err() {
        let _ = tree.reap().await;
        return Err("command process identity unavailable".into());
    }
    let Some(mut stdin) = tree.child.stdin.take() else {
        let _ = tree.reap().await;
        return Err("command stdin unavailable".into());
    };
    // A mode change or timeout during systemd/bwrap admission must never release
    // the command. Before this one-shot signal the sandbox waits at its bootstrap.
    let admitted = if *stop.borrow() || Instant::now() >= deadline {
        false
    } else {
        tokio::select! {biased;
            _=stop.wait_for(|v|*v)=>false,
            _=tokio::time::sleep_until(deadline)=>false,
            r=stdin.write_all(b"go\n")=>r.is_ok()
        }
    };
    drop(stdin);
    if !admitted {
        tree.reap()
            .await
            .map_err(|_| ToolError::from("command cleanup unproven"))?;
        return Err("command stopped before dispatch".into());
    }
    let out = Arc::new(Mutex::new(Vec::new()));
    let mut stdout = tree.child.stdout.take().ok_or("missing command stdout")?;
    let stderr = tree.child.stderr.take().ok_or("missing command stderr")?;
    let buffer = out.clone();
    let mut capture = tokio::spawn(async move {
        let mut started = vec![0u8; id.len() + 1];
        stdout.read_exact(&mut started).await?;
        if started != format!("{id}\n").as_bytes() {
            return Err(invalid());
        }
        tokio::try_join!(collect(stdout, buffer.clone()), collect(stderr, buffer)).map(|_| ())
    });
    let mut drained = false;
    let result = loop {
        tokio::select! {biased;
            _=stop.wait_for(|v|*v)=>break Err(ToolError::from("command cancelled")),
            _=tokio::time::sleep_until(deadline)=>break Err(ToolError::from("command timed out")),
            completed=&mut capture,if !drained=>{
                drained=true;
                if !matches!(completed,Ok(Ok(()))){break Err(ToolError::from("command output limit exceeded or sandbox unavailable"))}
            }
            v=tree.child.wait()=>break v.map_err(ToolError::from),
        }
    };
    // Do not wait for orphaned writers to close inherited pipes before reap.
    // Root process settlement revokes the entire scope, even after a zero exit.
    let reaped = tree.reap().await.is_ok();
    if !drained
        && !matches!(
            tokio::time::timeout(Duration::from_secs(2), &mut capture).await,
            Ok(Ok(Ok(())))
        )
    {
        capture.abort();
        return Err("sandbox setup or output capture failed".into());
    }
    if !reaped {
        return Err("command process tree cleanup unproven".into());
    }
    let status = result?;
    let bytes = out
        .lock()
        .map_err(|_| ToolError::from("missing command result"))?
        .clone();
    let full = String::from_utf8_lossy(&bytes).into_owned();
    let (output, artifact) = if full.len() > PAGE {
        let scope = COMMAND_SCOPE
            .try_with(Clone::clone)
            .map_err(|_| ToolError::from("missing artifact audience"))?;
        let c = crate::db::open(root.join("host.sqlite3"), crate::db::Policy::Worker)
            .map_err(|_| ToolError::from("artifact store unavailable"))?;
        let id = Uuid::new_v4().to_string();
        crate::db::codemode::save_overflow_artifact(
            &c,
            &root,
            &id,
            scope.scope,
            &scope.conversation,
            &scope.turn,
            Some(&scope.script),
            full.as_bytes(),
            crate::db::activity::now(),
        )?;
        let a = full.floor_char_boundary(PAGE / 2 - 32);
        let b = full.ceil_char_boundary(full.len() - PAGE / 2 + 32);
        (
            format!(
                "{}\n[… full command output in artifact …]\n{}",
                &full[..a],
                &full[b..]
            ),
            Some(id),
        )
    } else {
        (full, None)
    };
    use std::os::unix::process::ExitStatusExt;
    Ok(
        json!({"output":output,"exit_code":status.code().unwrap_or_else(||128+status.signal().unwrap_or(0)),
        "truncated":artifact.is_some(),"overflow_id":artifact,"wall_time_ms":now.elapsed().as_millis().min(u64::MAX as u128) as u64}),
    )
}
