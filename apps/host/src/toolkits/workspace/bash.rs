//! Executable commands require *both* an owned process scope and an isolated
//! mount/network namespace. A chdir (or a scrubbed environment) is not a sandbox.
use super::super::super::ProcessTree;
use super::super::codemode::{
    self,
    roles::capabilities,
    supervisor::{COMMAND_SCOPE, CommandScope},
};
use super::{
    Result, ToolError,
    paths::{self, PathPolicy},
};
use crate::db::{
    activity::Scope,
    codemode::bash_output::{self as store, Log, Owner, Status, Writer},
};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    os::{fd::AsRawFd, unix::fs::MetadataExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::{mpsc, watch},
    time::Instant,
};
use uuid::Uuid;

const PAGE: usize = 40 * 1024;
const GONE: &str = "Saved Bash output unavailable: expired, missing, or not granted here";
const STALE: &str = "Bash working directory changed. Choose a current cwd and submit a new call.";

#[derive(Clone, PartialEq, Eq)]
enum Input {
    Command {
        command: String,
        cwd: Option<String>,
        timeout_ms: Option<u64>,
    },
    Saved(String),
}
#[derive(Clone)]
pub(in super::super) struct ApprovalTarget {
    input: Input,
    pipe: Option<String>,
    pub(in super::super) project_id: String,
    mount: PathBuf,
    cwd: PathBuf,
    pub(in super::super) alias: String,
    mount_fd: Arc<fs::File>,
    cwd_fd: Arc<fs::File>,
    identities: [(u64, u64); 2],
}

impl PartialEq for ApprovalTarget {
    fn eq(&self, other: &Self) -> bool {
        self.input == other.input
            && self.pipe == other.pipe
            && self.project_id == other.project_id
            && self.mount == other.mount
            && self.cwd == other.cwd
            && self.identities == other.identities
            && self.alias == other.alias
    }
}
impl Eq for ApprovalTarget {}

impl ApprovalTarget {
    pub(in super::super) fn read_only(&self) -> bool {
        matches!(self.input, Input::Saved(_)) && self.pipe.is_none()
    }
    pub(in super::super) fn description(&self) -> String {
        let mut text = match &self.input {
            Input::Saved(id) => format!("Read saved output: {id}"),
            Input::Command { command, .. } => command.clone(),
        };
        if let Some(pipe) = &self.pipe {
            text.push_str("\nFilter saved output on stdin:\n");
            text.push_str(pipe);
        }
        text
    }
    fn owns(&self, log: &Log) -> bool {
        self.project_id == log.owner.project_id
            && self.mount == log.owner.worktree_root
            && self.cwd == log.owner.cwd
            && log.matches_dirs(&self.mount_fd, &self.cwd_fd)
    }
}

fn identity(file: &fs::File) -> io::Result<(u64, u64)> {
    let m = file.metadata()?;
    if !m.is_dir() {
        return Err(invalid());
    }
    Ok((m.dev(), m.ino()))
}

pub(in super::super) fn valid_id(s: &str) -> bool {
    s.strip_prefix("run-")
        .and_then(|v| Uuid::parse_str(v).ok().map(|id| (id, v)))
        .is_some_and(|(id, v)| {
            id.get_version_num() == 4
                && id.get_variant() == uuid::Variant::RFC4122
                && id.to_string() == v
        })
}

fn parse(policy: &PathPolicy, args: &Value) -> Result<(Input, Option<String>)> {
    if args.get("id").is_some()
        && ["cwd", "project", "timeout_ms"]
            .iter()
            .any(|k| args.get(*k).is_some())
    {
        let id = args["id"]
            .as_str()
            .filter(|s| valid_id(s))
            .unwrap_or("YOUR_OUTPUT_ID");
        let retry = format!("await bash({{ id: {} }})", json!(id));
        return Err(ToolError(
            json!({"code":"bash_input","message":format!("Saved output keeps its original cwd and accepts only id and optional pipe. Try: {retry}"),"retry":retry}),
        ));
    }
    if args.get("project").is_some() {
        let mut e = ToolError::from(policy.bash_cwd_error(None));
        let m = e.0["message"]
            .as_str()
            .unwrap_or("Choose a current cwd.")
            .to_owned();
        e.0["message"] = json!(format!("Bash uses cwd, not project. {m}"));
        return Err(e);
    }
    codemode::check(&codemode::catalog::bash_input(), args)?;
    let script = |s: &str| {
        !s.trim().is_empty()
            && s.len() <= 16 * 1024
            && !s
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\t' | '\n'))
    };
    let pipe = args.get("pipe").and_then(Value::as_str).map(str::to_owned);
    if pipe.as_deref().is_some_and(|s| !script(s)) {
        return Err("Expected a nonempty pipe of at most 16 KiB".into());
    }
    let input = if let Some(command) = args["command"].as_str() {
        if !script(command) {
            return Err("Expected a nonempty shell command of at most 16 KiB".into());
        }
        Input::Command {
            command: command.into(),
            cwd: args["cwd"].as_str().map(str::to_owned),
            timeout_ms: args["timeout_ms"].as_u64(),
        }
    } else {
        let id = args["id"].as_str().filter(|s| valid_id(s)).ok_or(GONE)?;
        Input::Saved(id.into())
    };
    Ok((input, pipe))
}

// Resolve the public selector via this grant (never via a Host path supplied by a caller).
// Holding both FDs across a human wait also rules out inode reuse after an unlink.
pub(in super::super) async fn prepare(
    policy: Arc<PathPolicy>,
    scope: Scope,
    conversation: String,
    args: Value,
) -> Result<ApprovalTarget> {
    blocking(move || {
        if !capabilities(policy.role).allow_bash {
            return Err("bash not granted".into());
        }
        let (input, pipe) = parse(&policy, &args)?;
        let log = if let Input::Saved(id) = &input {
            Some(
                store::lookup(&policy.host_data_dir, scope, &conversation, id)
                    .map_err(|_| GONE)?
                    .ok_or(GONE)?,
            )
        } else {
            None
        };
        let dirs = policy.bash_workdirs();
        let resolve_root = |m: &paths::ProjectMount| -> Result<_> {
            let fd = paths::open_object(&m.worktree_root, &m.worktree_root)
                .map_err(|_| policy.bash_cwd_error(None))?;
            let alias = dirs
                .choices
                .iter()
                .find(|c| m.matches_bash_cwd_pin(&c.cwd, &fd))
                .ok_or_else(|| policy.bash_cwd_error(None))?;
            Ok((fd, alias.cwd.clone()))
        };
        let (mount, cwd, root_fd, alias_root) = match (&input, &log) {
            (Input::Command { cwd, .. }, _) => {
                let (m, selected) = policy.resolve_bash_cwd(cwd.as_deref())?;
                let (fd, alias) = resolve_root(m)?;
                // Replacing the root between resolution and pinning must not
                // silently redirect an explicitly requested virtual selector.
                if let Some(requested) = cwd.as_deref().map(Path::new)
                    && requested.is_absolute()
                    && !requested.starts_with(&alias)
                {
                    return Err(policy.bash_cwd_error(cwd.as_deref()).into());
                }
                (m, selected, fd, alias)
            }
            (Input::Saved(_), Some(saved)) => {
                let o = &saved.owner;
                let m = policy
                    .projects
                    .iter()
                    .find(|p| p.project_id == o.project_id && p.worktree_root == o.worktree_root)
                    .ok_or(GONE)?;
                let (fd, alias) = resolve_root(m).map_err(|_| GONE)?;
                let rel = o.cwd.strip_prefix(&o.worktree_root).map_err(|_| GONE)?;
                let full = Path::new(&alias).join(rel);
                let (selected, cwd) = policy
                    .resolve_bash_cwd(Some(full.to_str().ok_or(GONE)?))
                    .map_err(|_| GONE)?;
                if selected.project_id != m.project_id || selected.worktree_root != m.worktree_root
                {
                    return Err(GONE.into());
                }
                (m, cwd, fd, alias)
            }
            _ => return Err(GONE.into()),
        };
        let root = &mount.worktree_root;
        let alias = Path::new(&alias_root).join(cwd.strip_prefix(root).map_err(|_| STALE)?);
        let dir_fd =
            paths::open_object(root, &cwd).map_err(|_| policy.bash_cwd_error(Some(&alias_root)))?;
        let target = ApprovalTarget {
            input,
            pipe,
            project_id: mount.project_id.clone(),
            mount: root.clone(),
            alias: alias
                .to_str()
                .ok_or(STALE)?
                .trim_end_matches('/')
                .to_owned(),
            cwd,
            identities: [identity(&root_fd)?, identity(&dir_fd)?],
            mount_fd: Arc::new(root_fd),
            cwd_fd: Arc::new(dir_fd),
        };
        if log.as_ref().is_some_and(|l| !target.owns(l)) {
            return Err(GONE.into());
        }
        Ok(target)
    })
    .await
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|_| ToolError::from("Bash operation interrupted"))?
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
        .find(|p| {
            // Keep the executable basename for multicall commands such as stat.
            // Validate the symlink target in the immutable store before using it.
            p.canonicalize().is_ok_and(|resolved| {
                resolved.starts_with("/nix/store")
                    && fs::metadata(resolved).is_ok_and(|m| {
                        m.is_file()
                            && m.uid() == 0
                            && m.mode() & 0o022 == 0
                            && m.mode() & 0o111 != 0
                    })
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

const SANITIZED_GIT_CONFIG: &[u8] =
    b"[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = false\n[safe]\n\tdirectory = /workspace\n";

fn data_fd(bytes: &[u8]) -> io::Result<fs::File> {
    let mut file = tempfile::tempfile()?;
    file.write_all(bytes)?;
    file.seek(SeekFrom::Start(0))?;
    Ok(file)
}

fn read_bounded_text(path: &Path) -> io::Result<String> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() > 4096 {
        return Err(invalid());
    }
    let mut buf = String::new();
    fs::File::open(path)?.take(4097).read_to_string(&mut buf)?;
    if buf.len() > 4096 {
        return Err(invalid());
    }
    Ok(buf)
}

fn ro_bind_if_regular(cmd: &mut Command, src: &Path, dst: &str) -> io::Result<()> {
    match fs::symlink_metadata(src) {
        Ok(meta) if meta.is_file() && meta.nlink() == 1 => {
            cmd.arg("--ro-bind").arg(src).arg(dst);
            Ok(())
        }
        Ok(_) => Err(invalid()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn ro_bind_if_dir(cmd: &mut Command, src: &Path, dst: &str) -> io::Result<()> {
    match fs::symlink_metadata(src) {
        Ok(meta) if meta.is_dir() => {
            cmd.arg("--ro-bind").arg(src).arg(dst);
            Ok(())
        }
        Ok(_) => Err(invalid()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn mount_ro_git_view(
    cmd: &mut Command,
    project: &Path,
    pin: &fs::File,
    keep_fds: &mut Vec<fs::File>,
) -> io::Result<()> {
    let dot_git = paths::fd_path(pin).join(".git");
    let git = match fs::symlink_metadata(&dot_git) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    cmd.args([
        "--setenv",
        "GIT_CONFIG_NOSYSTEM",
        "1",
        "--setenv",
        "GIT_CONFIG_GLOBAL",
        "/dev/null",
        "--setenv",
        "GIT_TERMINAL_PROMPT",
        "0",
    ]);
    if git.is_dir() {
        let git_dir = project.join(".git").canonicalize()?;
        if !git_dir.starts_with(project) || !git_dir.is_dir() {
            return Err(invalid());
        }
        let cfg = data_fd(SANITIZED_GIT_CONFIG)?;
        let cfg_fd = cfg.as_raw_fd();
        keep_fds.push(cfg);
        cmd.args(["--tmpfs", "/workspace/.git"]);
        ro_bind_if_regular(cmd, &git_dir.join("HEAD"), "/workspace/.git/HEAD")?;
        ro_bind_if_regular(cmd, &git_dir.join("index"), "/workspace/.git/index")?;
        ro_bind_if_dir(cmd, &git_dir.join("objects"), "/workspace/.git/objects")?;
        ro_bind_if_dir(cmd, &git_dir.join("refs"), "/workspace/.git/refs")?;
        ro_bind_if_regular(
            cmd,
            &git_dir.join("packed-refs"),
            "/workspace/.git/packed-refs",
        )?;
        cmd.args([
            "--ro-bind-data",
            &cfg_fd.to_string(),
            "/workspace/.git/config",
        ]);
        cmd.args(["--remount-ro", "/workspace/.git"]);
        Ok(())
    } else if git.is_file() && git.nlink() == 1 {
        let raw = read_bounded_text(&dot_git)?;
        let Some(target) = raw
            .lines()
            .next()
            .and_then(|l| l.trim().strip_prefix("gitdir:"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            cmd.args(["--ro-bind", "/dev/null", "/workspace/.git"]);
            return Ok(());
        };
        let worktree_git = {
            let p = Path::new(target);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                project.join(p)
            }
            .canonicalize()?
        };
        if !worktree_git.is_dir() {
            return Err(invalid());
        }
        let common_git = match read_bounded_text(&worktree_git.join("commondir")) {
            Ok(rel) => {
                let rel = rel.trim();
                let p = Path::new(rel);
                if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    worktree_git.join(p)
                }
                .canonicalize()?
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => worktree_git.clone(),
            Err(err) => return Err(err),
        };
        if !common_git.is_dir() {
            return Err(invalid());
        }
        let cfg = data_fd(SANITIZED_GIT_CONFIG)?;
        let commondir = data_fd(b"../common\n")?;
        let gitdir = data_fd(b"/workspace/.git\n")?;
        let dotgit_data = data_fd(b"gitdir: /run/sakti-git/worktree\n")?;
        let (cfg_fd, commondir_fd, gitdir_fd, dotgit_fd) = (
            cfg.as_raw_fd(),
            commondir.as_raw_fd(),
            gitdir.as_raw_fd(),
            dotgit_data.as_raw_fd(),
        );
        keep_fds.extend([cfg, commondir, gitdir, dotgit_data]);

        cmd.args([
            "--tmpfs",
            "/run/sakti-git",
            "--dir",
            "/run/sakti-git/worktree",
            "--dir",
            "/run/sakti-git/common",
        ]);
        ro_bind_if_regular(
            cmd,
            &worktree_git.join("HEAD"),
            "/run/sakti-git/worktree/HEAD",
        )?;
        ro_bind_if_regular(
            cmd,
            &worktree_git.join("index"),
            "/run/sakti-git/worktree/index",
        )?;
        cmd.args([
            "--ro-bind-data",
            &commondir_fd.to_string(),
            "/run/sakti-git/worktree/commondir",
            "--ro-bind-data",
            &gitdir_fd.to_string(),
            "/run/sakti-git/worktree/gitdir",
            "--ro-bind-data",
            &cfg_fd.to_string(),
            "/run/sakti-git/common/config",
        ]);
        ro_bind_if_dir(
            cmd,
            &common_git.join("objects"),
            "/run/sakti-git/common/objects",
        )?;
        ro_bind_if_dir(cmd, &common_git.join("refs"), "/run/sakti-git/common/refs")?;
        ro_bind_if_regular(
            cmd,
            &common_git.join("packed-refs"),
            "/run/sakti-git/common/packed-refs",
        )?;
        cmd.args([
            "--remount-ro",
            "/run/sakti-git",
            "--ro-bind-data",
            &dotgit_fd.to_string(),
            "/workspace/.git",
        ]);
        Ok(())
    } else {
        Err(invalid())
    }
}

pub(in super::super) fn sandbox(
    project: &Path,
    cwd: &Path,
    argv: &[OsString],
    marker: Option<&str>,
    read_only: bool,
    active: impl Fn() -> bool,
) -> io::Result<Command> {
    sandbox_at(project, cwd, argv, marker, None, read_only, active)
}
fn sandbox_at(
    project: &Path,
    cwd: &Path,
    argv: &[OsString],
    marker: Option<&str>,
    target: Option<&ApprovalTarget>,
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
    if let Some(t) = target
        && (identity(&pin)? != t.identities[0]
            || identity(&paths::open_object(project, cwd)?)? != t.identities[1])
    {
        return Err(invalid());
    }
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
    let mut keep_fds = Vec::new();
    mount_ro_git_view(&mut cmd, project, &pin, &mut keep_fds)?;
    cmd.arg("--chdir")
        .arg(Path::new("/workspace").join(rel))
        .arg("--")
        .arg(&shell);
    if let Some(id) = marker {
        // bwrap has already performed chdir. Verify the actual working inode
        // before allowing user source to run (a concurrent rename cannot retarget ".").
        // Emit a positive marker after consuming *only* the gate; Host sends no log
        // bytes until it has read this marker, so shell read-ahead cannot steal stdin.
        let t = target.ok_or_else(invalid)?;
        let (dev, ino) = t.identities[1];
        cmd.args(["-c",r#"[ "$("$2" -Lc '%d:%i' .)" = "$3" ] || exit 125; printf '%s:ready\n' "$1"; IFS= read -r gate && [ "$gate" = go ] || exit 125; printf '%s\n' "$1"; shift 3; exec "$@""#, "sakti-shell",id])
            .arg(tool(&bins,"stat")?).arg(format!("{dev}:{ino}")).arg(&shell);
    }
    cmd.args(argv);
    // SAFETY: only the child's FD_CLOEXEC flags are cleared on owned FDs kept alive
    // in the closure until exec. Bubblewrap consumes pin via --bind-fd and data FDs
    // via --ro-bind-data.
    unsafe {
        cmd.pre_exec(move || {
            if libc::fcntl(pin.as_raw_fd(), libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            for f in &keep_fds {
                if libc::fcntl(f.as_raw_fd(), libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    Ok(cmd)
}

// Bounded independent preview: retaining a small head and tail never limits draining.
#[derive(Default)]
struct Preview {
    head: Vec<u8>,
    tail: std::collections::VecDeque<u8>,
    total: usize,
}
impl Preview {
    fn push(&mut self, mut piece: &[u8]) {
        let half = PAGE / 2 - 128;
        self.total = self.total.saturating_add(piece.len());
        let n = (half - self.head.len()).min(piece.len());
        self.head.extend_from_slice(&piece[..n]);
        piece = &piece[n..];
        if piece.len() >= half {
            self.tail.clear();
            piece = &piece[piece.len() - half..];
        }
        let excess = (self.tail.len() + piece.len()).saturating_sub(half);
        self.tail.drain(..excess);
        self.tail.extend(piece.iter().copied());
    }
    fn render(mut self) -> (String, bool) {
        let clipped = self.total > self.head.len() + self.tail.len();
        if clipped {
            self.head
                .extend_from_slice(b"\n[... excerpt clipped ...]\n");
        }
        self.head.extend(self.tail);
        let mut s = String::from_utf8_lossy(&self.head).into_owned();
        // Invalid UTF-8 can expand during display; never truncate inside a scalar.
        let expanded = s.len() > PAGE;
        if expanded {
            s.truncate(s.floor_char_boundary(PAGE - 8));
            s.push_str(" […]");
        }
        (s, clipped || expanded)
    }
}

async fn collect(mut input: impl AsyncRead + Unpin, tx: mpsc::Sender<Vec<u8>>) -> io::Result<()> {
    let mut buf = [0; 8192];
    loop {
        let n = input.read(&mut buf).await?;
        if n == 0 {
            return Ok(());
        }
        tx.send(buf[..n].to_vec()).await.map_err(|_| invalid())?;
    }
}

// Host keeps the flock/immutable FD. Only bytes cross the sandbox pipe, and only
// after stdout acknowledges that the admission shell has consumed the go marker.
async fn feed(mut stdin: tokio::process::ChildStdin, source: Option<fs::File>) -> io::Result<()> {
    let Some(mut file) = source else {
        return Ok(());
    };
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(4);
    let reader = tokio::task::spawn_blocking(move || -> io::Result<()> {
        let mut buf = [0; 8192];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 || tx.blocking_send(buf[..n].to_vec()).is_err() {
                return Ok(());
            }
        }
    });
    let mut result = Ok(());
    while let Some(bytes) = rx.recv().await {
        if let Err(e) = stdin.write_all(&bytes).await {
            if e.kind() != io::ErrorKind::BrokenPipe {
                result = Err(e);
            }
            break;
        }
    }
    drop(rx);
    drop(stdin);
    reader.await.map_err(|_| invalid())??;
    result
}

struct ShellResult {
    log: Option<Log>,
    status: Status,
    exit: Option<i32>,
    view: (String, bool),
    capture_failed: bool,
}

fn start_log(
    root: &Path,
    scope: &CommandScope,
    t: &ApprovalTarget,
    command: &str,
) -> Result<Writer> {
    let owner = Owner {
        scope: scope.scope,
        conversation_id: scope.conversation.clone(),
        turn_id: scope.turn.clone(),
        script_id: scope.script.clone(),
        ordinal: scope.ordinal,
        project_id: t.project_id.clone(),
        worktree_root: t.mount.clone(),
        cwd: t.cwd.clone(),
    };
    let writer =
        Writer::start(root, owner, command).map_err(|_| "Bash output storage unavailable")?;
    if !writer.matches_dirs(&t.mount_fd, &t.cwd_fd) {
        return Err(STALE.into());
    }
    let c = crate::db::open(root.join("host.sqlite3"), crate::db::Policy::Worker)
        .map_err(|_| "Cannot attach Bash output receipt")?;
    let n = c
        .execute(
            "UPDATE conversation_tool_calls SET detail_preview=?1
         WHERE scope=?2 AND turn_id=?3 AND ordinal=?4 AND parent_script_id=?5 AND name='bash'
           AND failed IS NULL AND ended_ms IS NULL
           AND EXISTS (SELECT 1 FROM codemode_runs WHERE script_id=?5 AND scope=?2
                       AND turn_id=?3 AND conversation_id=?6 AND status='running')",
            rusqlite::params![
                format!("Output ID: {}", writer.id()),
                scope.scope.key(),
                scope.turn,
                scope.ordinal,
                scope.script,
                scope.conversation
            ],
        )
        .map_err(|_| "Cannot attach Bash output receipt")?;
    if n != 1 {
        return Err("Bash tool activity no longer current".into());
    }
    Ok(writer)
}

async fn run_shell(
    scope: &CommandScope,
    t: &ApprovalTarget,
    args: &Value,
    script: &str,
    source: Option<fs::File>,
    deadline: Instant,
    mut stop: watch::Receiver<bool>,
) -> Result<ShellResult> {
    if *stop.borrow() || Instant::now() >= deadline {
        return Err("Command stopped before dispatch".into());
    }
    scope.check_bash(args).await?;
    let root = scope.policy.host_data_dir.clone();
    let owned = t.clone();
    let r = root.clone();
    let command = script.to_owned();
    let id = Uuid::new_v4().to_string();
    let marker = id.clone();
    let live = stop.clone();
    let mut tree = blocking(move || {
        let argv = [OsString::from("-c"), OsString::from(command)];
        let cmd = sandbox_at(
            &owned.mount,
            &owned.cwd,
            &argv,
            Some(&marker),
            Some(&owned),
            false,
            || !*live.borrow() && Instant::now() < deadline,
        )?;
        if *live.borrow() || Instant::now() >= deadline {
            return Err("Command stopped before dispatch".into());
        }
        ProcessTree::required_scope(cmd, &r, Some(&marker))
            .map_err(|_| ToolError::from("Required command scope unavailable"))
    })
    .await?;
    if tree.verify().is_err() {
        let _ = tree.reap().await;
        return Err("Command process identity unavailable".into());
    }
    let (Some(mut stdin), Some(mut stdout), Some(stderr)) = (
        tree.child.stdin.take(),
        tree.child.stdout.take(),
        tree.child.stderr.take(),
    ) else {
        let _ = tree.reap().await;
        return Err("Command streams unavailable".into());
    };
    // No source reservation or dispatch until the contained bootstrap has
    // positively identified its actual working directory and is waiting on us.
    let ready = format!("{id}:ready\n");
    let mut probe = vec![0; ready.len()];
    let waiting = tokio::select! {biased;
        _=stop.wait_for(|v|*v)=>false,
        _=tokio::time::sleep_until(deadline)=>false,
        read=stdout.read_exact(&mut probe)=>read.is_ok() && probe==ready.as_bytes(),
    };
    if !waiting {
        tree.reap().await.map_err(|_| "Command cleanup unproven")?;
        return Err("Sandbox or working directory unavailable before admission".into());
    }
    if let Err(e) = scope.check_bash(args).await {
        tree.reap().await.map_err(|_| "Command cleanup unproven")?;
        return Err(e);
    }
    let writer = if source.is_none() {
        let (scope, target, command) = (scope.clone(), t.clone(), script.to_owned());
        match blocking(move || start_log(&root, &scope, &target, &command)).await {
            Ok(w) => Some(w),
            Err(e) => {
                let _ = tree.reap().await;
                return Err(e);
            }
        }
    } else {
        None
    };
    let (tx, mut rx) = mpsc::channel::<Vec<u8>>(8);
    let spool = tokio::task::spawn_blocking(move || {
        let mut view = Preview::default();
        let mut writer = writer;
        let mut failed = false;
        while let Some(bytes) = rx.blocking_recv() {
            view.push(&bytes);
            // Retention cap stops storage growth, never consumption of process output.
            if !failed
                && let Some(w) = &mut writer
                && w.append(&bytes).is_err()
            {
                failed = true;
            }
        }
        (writer, view, failed)
    });
    let recheck = scope.check_bash(args).await;
    let gate = if recheck.is_err() || *stop.borrow() || Instant::now() >= deadline {
        false
    } else {
        tokio::select! {biased;
            _=stop.wait_for(|v|*v)=>false,
            _=tokio::time::sleep_until(deadline)=>false,
            x=stdin.write_all(b"go\n")=>x.is_ok()
        }
    };
    let mut capture = tokio::spawn(async move {
        let (out, err) = tokio::join!(
            async {
                let mut actual = vec![0; id.len() + 1];
                stdout.read_exact(&mut actual).await?;
                if actual != format!("{id}\n").as_bytes() || !gate {
                    return Err(invalid());
                }
                tokio::try_join!(feed(stdin, source), collect(stdout, tx.clone())).map(|_| ())
            },
            collect(stderr, tx.clone())
        );
        out.and(err)
    });
    let mut capture_done = false;
    let mut capture_failed = false;
    let (status, exit) = if !gate {
        (
            if Instant::now() >= deadline {
                Status::TimedOut
            } else {
                Status::Interrupted
            },
            None,
        )
    } else {
        loop {
            tokio::select! {biased;
                _=stop.wait_for(|v|*v)=>break (Status::Interrupted,None),
                _=tokio::time::sleep_until(deadline)=>break (Status::TimedOut,None),
                done=&mut capture,if !capture_done=>{
                    capture_done=true;
                    if !matches!(done,Ok(Ok(()))) {capture_failed=true;break (Status::Interrupted,None);}
                }
                result=tree.child.wait()=>break match result.ok().and_then(|s| s.code()) {
                    Some(n)=>(Status::Completed,Some(n)),None=>(Status::Interrupted,None),
                },
            }
        }
    };
    // Waiting for EOF before killing surviving writers can hang forever.
    let reaped = tree.reap().await.is_ok();
    if !capture_done
        && !matches!(
            tokio::time::timeout(Duration::from_secs(2), &mut capture).await,
            Ok(Ok(Ok(())))
        )
    {
        capture.abort();
        capture_failed = true;
    }
    let (writer, view, append_failed) =
        spool.await.map_err(|_| "Bash output capture interrupted")?;
    capture_failed |= append_failed;
    let status = if !reaped { Status::Interrupted } else { status };
    let exit = if reaped { exit } else { None };
    let log = if let Some(mut writer) = writer {
        Some(
            blocking(move || {
                if capture_failed {
                    writer.mark_incomplete();
                }
                writer
                    .finish(status, exit)
                    .map_err(|_| ToolError::from("Cannot finalize Bash output receipt"))
            })
            .await?,
        )
    } else {
        None
    };
    if !reaped {
        return match log {
            Some(log) => Err(ToolError(json!({
                "code": "command_cleanup_unproven", "output_id": log.id,
                "message": format!("Command cleanup unproven. Output ID: {}. Do not rerun the command.", log.id)
            }))),
            None => Err("Filter process tree cleanup unproven".into()),
        };
    }
    recheck?;
    Ok(ShellResult {
        log,
        status,
        exit,
        view: view.render(),
        capture_failed,
    })
}

fn state(s: Status) -> &'static str {
    match s {
        Status::Completed => "completed",
        Status::Interrupted => "interrupted",
        Status::TimedOut => "timed_out",
    }
}

async fn open_saved(
    scope: &CommandScope,
    t: &ApprovalTarget,
    args: &Value,
    id: &str,
) -> Result<(Log, fs::File)> {
    scope.check_bash(args).await?;
    let (root, scope_id, cid, t, id) = (
        scope.policy.host_data_dir.clone(),
        scope.scope,
        scope.conversation.clone(),
        t.clone(),
        id.to_owned(),
    );
    blocking(move || {
        let (log, file) = store::open(&root, scope_id, &cid, &id)
            .map_err(|_| GONE)?
            .ok_or(GONE)?;
        if !t.owns(&log) {
            return Err(GONE.into());
        }
        Ok((log, file))
    })
    .await
}

pub(crate) async fn execute(
    root: &Path,
    policy: &PathPolicy,
    args: &Value,
    remaining: Duration,
    stop: watch::Receiver<bool>,
) -> Result<Value> {
    if !capabilities(policy.role).allow_bash || root != policy.host_data_dir {
        return Err("bash not granted".into());
    }
    let scope = COMMAND_SCOPE
        .try_with(Clone::clone)
        .map_err(|_| "Missing supervised Bash context")?;
    let t = scope.bash.as_ref().ok_or("Missing Bash admission")?;
    let now = Instant::now();
    let limit = match t.input {
        Input::Command { timeout_ms, .. } => timeout_ms.unwrap_or(120000),
        Input::Saved(_) => 120000,
    };
    let deadline = now + remaining.min(Duration::from_millis(limit));
    let (log, mut view, mut reader) = match &t.input {
        Input::Command { command, .. } => {
            let done = run_shell(&scope, t, args, command, None, deadline, stop.clone()).await?;
            (
                done.log.ok_or("Bash output receipt unavailable")?,
                done.view,
                None,
            )
        }
        Input::Saved(id) => {
            let (log, file) = open_saved(&scope, t, args, id).await?;
            if t.read_only() {
                let view = blocking(move || {
                    let mut file = file;
                    let mut view = Preview::default();
                    let mut bytes = [0; 8192];
                    loop {
                        let n = file.read(&mut bytes)?;
                        if n == 0 {
                            break;
                        }
                        view.push(&bytes[..n]);
                    }
                    Ok(view.render())
                })
                .await?;
                (log, view, None)
            } else {
                (log, (String::new(), false), Some(file))
            }
        }
    };
    let mut receipt = json!({"output_id":log.id,"command":log.command,"command_status":state(log.status),"exit_code":log.exit_code});
    if let Some(pipe) = &t.pipe {
        let pipe_run = async {
            // Interrupted newly-started commands are not permission to start another
            // process. A later explicitly admitted replay can inspect the partial log.
            if matches!(t.input, Input::Command { .. }) && log.status != Status::Completed {
                return Err(ToolError::from("Original process did not complete"));
            }
            let file = match reader.take() {
                Some(f) => f,
                None => open_saved(&scope, t, args, &log.id).await?.1,
            };
            run_shell(&scope, t, args, pipe, Some(file), deadline, stop.clone()).await
        }
        .await;
        match pipe_run {
            Ok(done) => {
                receipt["pipe_status"] = json!(if (done.capture_failed
                    && done.status == Status::Completed)
                    || done.exit.is_some_and(|n| n > 1)
                {
                    "failed"
                } else {
                    state(done.status)
                });
                receipt["pipe_exit_code"] = json!(done.exit);
                view = done.view;
                view.1 |= done.capture_failed;
            }
            Err(e) => {
                receipt["pipe_status"] = json!(if *stop.borrow() {
                    "interrupted"
                } else if Instant::now() >= deadline {
                    "timed_out"
                } else {
                    "failed"
                });
                receipt["pipe_exit_code"] = Value::Null;
                let why = e.0["message"].as_str().unwrap_or("Filter unavailable");
                view = (
                    format!("{why}. The original output ID is unchanged."),
                    false,
                );
            }
        }
    }
    // A live provider turn can outlast the particular worktree grant. Do not
    // publish bytes after revocation, even if the parent conversation is still current.
    scope.check_bash(args).await?;
    receipt["truncated"] = json!(log.truncated || view.1);
    receipt["output"] = json!(view.0);
    receipt["wall_time_ms"] = json!(u64::try_from(now.elapsed().as_millis()).unwrap_or(u64::MAX));
    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_inputs_fail_before_any_offer_or_launcher() {
        use super::codemode::roles::CodemodeRole;
        let p = PathPolicy {
            role: CodemodeRole::BuildWorker,
            host_data_dir: PathBuf::from("/unused"),
            home_dir: None,
            projects: vec![],
            other_registered_project_roots: vec![],
            allowed_external_roots: None,
        };
        let id = format!("run-{}", Uuid::new_v4());
        for args in [
            json!({}),
            json!({"command":"x","id":id}),
            json!({"command":"x","unused":true}),
            json!({"command":"  "}),
            json!({"command":"x".repeat(16_385)}),
            json!({"command":"x","pipe":""}),
            json!({"command":"x","pipe":"x".repeat(16_385)}),
            json!({"command":"x","timeout_ms":999}),
            json!({"command":"x","timeout_ms":600_001}),
            json!({"command":"x","timeout_ms":1000.1}),
            json!({"command":"x","cwd":null}),
            json!({"id":id,"cwd":"."}),
            json!({"id":id,"timeout_ms":3000}),
            json!({"id":Uuid::new_v4().to_string()}),
            json!({"id":id.to_uppercase()}),
            json!({"id":id,"pipe":"   "}),
        ] {
            assert!(parse(&p, &args).is_err(), "{args}");
        }
        assert!(
            parse(
                &p,
                &json!({"command":"x","timeout_ms":1000,"pipe":"grep FAIL"})
            )
            .is_ok()
        );
        assert!(parse(&p, &json!({"id":id})).is_ok());
        assert!(parse(&p, &json!({"id":id,"pipe":"head -c 1"})).is_ok());
    }

    #[test]
    fn preview_preserves_small_binary_and_bounded_large_edges() {
        let mut small = Preview::default();
        small.push(&[0xe2]);
        small.push(&[0x82, 0xac, b'\n']);
        assert_eq!(small.render(), ("€\n".into(), false));
        let mut large = Preview::default();
        large.push(b"HEADER");
        large.push(&vec![b'x'; PAGE * 3]);
        large.push(b"END");
        let (shown, cut) = large.render();
        assert!(
            cut && shown.starts_with("HEADER") && shown.ends_with("END") && shown.len() <= PAGE
        );
        let mut invalid = Preview::default();
        invalid.push(&vec![0xff; PAGE]);
        let (shown, cut) = invalid.render();
        assert!(cut && shown.len() <= PAGE);
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    async fn run_in_sandbox(root: &Path, script: &str) -> std::process::Output {
        let argv = vec![OsString::from("-c"), OsString::from(script)];
        let mut cmd = sandbox(root, root, &argv, None, false, || true).unwrap();
        cmd.output().await.unwrap()
    }

    #[tokio::test]
    async fn bwrap_private_ro_git_view_allows_inspection_and_blocks_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q", "-b", "main"]);
        fs::write(repo.join("hello.txt"), "one\n").unwrap();
        git(&repo, &["add", "hello.txt"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "-qm",
                "initial commit",
            ],
        );
        // Inject sensitive host-only git config entries to verify they are hidden.
        git(
            &repo,
            &[
                "config",
                "remote.origin.url",
                "https://secret-token@example.com/private.git",
            ],
        );
        git(&repo, &["config", "core.fsmonitor", "/bin/false"]);

        // Create a linked worktree on a separate branch.
        let wt = tmp.path().join("wt-feature");
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feature/demo",
                wt.to_str().unwrap(),
            ],
        );
        fs::write(repo.join("hello.txt"), "one\ntwo\n").unwrap();
        fs::write(wt.join("hello.txt"), "one\nworktree-edit\n").unwrap();

        // Check whether bwrap user namespaces work in this environment.
        let probe = run_in_sandbox(&repo.canonicalize().unwrap(), "true").await;
        if !probe.status.success() {
            let err = String::from_utf8_lossy(&probe.stderr);
            if err.contains("setting up uid map")
                || err.contains("No permissions to creating new namespace")
                || err.contains("Operation not permitted")
            {
                return;
            }
            panic!("unexpected bwrap probe failure: {err}");
        }

        for (label, checkout, expected_branch, expected_diff) in [
            ("standard", repo.canonicalize().unwrap(), "main", "+two"),
            (
                "worktree",
                wt.canonicalize().unwrap(),
                "feature/demo",
                "+worktree-edit",
            ),
        ] {
            let inspect = run_in_sandbox(
                &checkout,
                "set -e
printf 'BRANCH=%s\\n' \"$(git branch --show-current)\"
printf 'STATUS=%s\\n' \"$(git status --short)\"
printf 'LOG=%s\\n' \"$(git log -n 1 --pretty=%s)\"
printf 'SHOW=%s\\n' \"$(git show --stat HEAD | head -n 1)\"
printf 'DIFF=%s\\n' \"$(git diff)\"
if git config --get remote.origin.url >/dev/null 2>&1; then echo LEAK_REMOTE; exit 91; fi
if git config --get core.fsmonitor >/dev/null 2>&1; then echo LEAK_FSMONITOR; exit 92; fi
",
            )
            .await;
            let stdout = String::from_utf8_lossy(&inspect.stdout);
            let stderr = String::from_utf8_lossy(&inspect.stderr);
            assert!(
                inspect.status.success(),
                "{label} inspection failed:\nstdout={stdout}\nstderr={stderr}"
            );
            assert!(
                stdout.contains(&format!("BRANCH={expected_branch}")),
                "{label}: {stdout}"
            );
            assert!(stdout.contains("STATUS= M hello.txt"), "{label}: {stdout}");
            assert!(stdout.contains("LOG=initial commit"), "{label}: {stdout}");
            assert!(stdout.contains("SHOW=commit "), "{label}: {stdout}");
            assert!(stdout.contains(expected_diff), "{label}: {stdout}");

            let mutate = run_in_sandbox(
                &checkout,
                "
if git add hello.txt >/dev/null 2>&1; then echo ADD_SUCCEEDED; exit 81; fi
if git -c user.name=X -c user.email=x@x commit -m nope >/dev/null 2>&1; then echo COMMIT_SUCCEEDED; exit 82; fi
if git config user.name evil >/dev/null 2>&1; then echo CONFIG_SUCCEEDED; exit 83; fi
if touch .git/pwned >/dev/null 2>&1; then echo TOUCH_SUCCEEDED; exit 84; fi
echo RO_ENFORCED
",
            )
            .await;
            let m_stdout = String::from_utf8_lossy(&mutate.stdout);
            let m_stderr = String::from_utf8_lossy(&mutate.stderr);
            assert!(
                mutate.status.success() && m_stdout.contains("RO_ENFORCED"),
                "{label} ro-enforcement failed:\nstdout={m_stdout}\nstderr={m_stderr}"
            );
        }
    }
}
