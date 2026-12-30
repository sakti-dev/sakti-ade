//! Native child ownership for the Blood script lifecycle service.

use std::{
    collections::{HashMap, VecDeque},
    fs::OpenOptions,
    io::{self, Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{MetadataExt, OpenOptionsExt},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, LazyLock, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

const OUTPUT_LIMIT: usize = 24 * 1024;
const MAX_LIVE: usize = 32;
const MAX_RETAINED: usize = 128;
const MAX_DISPATCH_INPUT: usize = 512 * 1024;
const MAX_SYNC_BYTES: usize = 256 * 1024;

type Output = Arc<Mutex<VecDeque<u8>>>;

struct ChildRun {
    child: Child,
    control: Option<ChildStdin>,
    output: Output,
    readers: [JoinHandle<()>; 2],
}

#[derive(Default)]
struct Children {
    live: HashMap<String, ChildRun>,
    retained: VecDeque<(String, Value)>,
}

static CHILDREN: LazyLock<Mutex<Children>> = LazyLock::new(Mutex::default);

fn read_output(mut pipe: impl Read + Send + 'static, output: Output) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut chunk = [0; 4096];
        loop {
            let Ok(length) = pipe.read(&mut chunk) else {
                break;
            };
            if length == 0 {
                break;
            }
            let Ok(mut bytes) = output.lock() else { break };
            let excess = (bytes.len() + length).saturating_sub(OUTPUT_LIMIT);
            bytes.drain(..excess);
            bytes.extend(&chunk[..length]);
        }
    })
}

fn snapshot(state: &str, code: Option<i32>, output: &Output) -> Value {
    let text = output
        .lock()
        .map(|bytes| {
            String::from_utf8_lossy(&bytes.iter().copied().collect::<Vec<_>>()).into_owned()
        })
        .unwrap_or_default();
    let mut boundary = text.len().min(OUTPUT_LIMIT);
    while !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    json!({"state": state, "exit_code": code, "output": &text[..boundary]})
}

fn exited(child: &Child) -> io::Result<bool> {
    // Observe exit before reaping the group leader so its PID cannot be recycled.
    let mut status = unsafe { std::mem::zeroed::<libc::siginfo_t>() };
    let result = unsafe {
        libc::waitid(
            libc::P_PID,
            child.id(),
            &mut status,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if result == 0 {
        Ok(unsafe { status.si_pid() } != 0)
    } else {
        Err(io::Error::last_os_error())
    }
}

fn cleanup(mut run: ChildRun, completed: bool) -> Value {
    // Close any live control pipe first so layered supervisor loops unwind cleanly.
    drop(run.control.take());
    let pid = run.child.id() as i32;
    // Every managed command is the leader of its own process group.
    let killed = unsafe { libc::kill(-pid, libc::SIGKILL) };
    let group_ok = killed == 0 || io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
    let deadline = Instant::now() + Duration::from_millis(750);
    let mut exit_status = None;
    while exit_status.is_none() && Instant::now() < deadline {
        match run.child.try_wait() {
            Ok(Some(status)) => exit_status = Some(status),
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(_) => break,
        }
    }
    while run.readers.iter().any(|reader| !reader.is_finished()) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    let drained = run.readers.iter().all(JoinHandle::is_finished);
    if drained {
        for reader in run.readers {
            let _ = reader.join();
        }
    }
    let (state, exit_code) = match (group_ok && drained, exit_status) {
        (true, Some(exit)) if completed && exit.success() => ("finished", exit.code()),
        (true, Some(exit)) if completed => ("failed", exit.code()),
        (true, Some(_)) => ("stopped", None),
        _ => ("cleanup_failed", None),
    };
    snapshot(state, exit_code, &run.output)
}

fn trusted_program(paths: &[PathBuf], name: &str) -> Option<PathBuf> {
    paths
        .iter()
        .filter_map(|path| path.join(name).canonicalize().ok())
        .find(|path| path.starts_with("/nix/store") && path.is_file())
}

fn push_bwrap_sandbox_base(
    command: &mut Command,
    paths: &[PathBuf],
    shell: &Path,
    env: &Path,
    allow_net: bool,
) -> Option<()> {
    let path = std::env::join_paths(paths).ok()?;
    command.env_clear();
    if allow_net {
        // Opt-in localhost access for dev servers (e.g. `astro dev`, `vite`) while
        // keeping every other namespace isolated and capabilities dropped.
        command.args([
            "--unshare-ipc",
            "--unshare-pid",
            "--unshare-uts",
            "--unshare-cgroup-try",
            "--unshare-user",
        ]);
    } else {
        command.args(["--unshare-all", "--unshare-user"]);
    }
    command
        .args([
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
        .arg(shell)
        .args(["/bin/sh", "--dir", "/usr/bin", "--symlink"])
        .arg(env)
        .args(["/usr/bin/env", "--setenv", "PATH"])
        .arg(path)
        .args([
            "--setenv",
            "HOME",
            "/tmp",
            "--setenv",
            "TMPDIR",
            "/tmp",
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
    Some(())
}

fn nix_store_paths() -> Option<Vec<PathBuf>> {
    Some(
        std::env::split_paths(&std::env::var_os("PATH")?)
            .filter(|path| path.is_absolute())
            .filter_map(|path| path.canonicalize().ok())
            .filter(|path| path.starts_with("/nix/store"))
            .collect(),
    )
}

fn valid_script_target(manager: &str, name: &str) -> bool {
    matches!(manager, "npm" | "pnpm" | "yarn" | "bun")
        && !name.is_empty()
        && name.len() <= 96
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b":_.-".contains(&byte))
}

fn valid_overlay_dir(path: &Path) -> bool {
    let Some(text) = path.to_str() else {
        return false;
    };
    path.is_absolute()
        && path.is_dir()
        && !text.contains(':')
        && !text.contains(',')
        && path.canonicalize().ok().as_deref() == Some(path)
}

fn scoped_command(
    manager: &str,
    name: &str,
    cwd: &Path,
    directory_id: &str,
    allow_net: bool,
) -> Option<Command> {
    let fd = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(cwd)
        .ok()?;
    let metadata = fd.metadata().ok()?;
    if format!("{}:{}", metadata.dev(), metadata.ino()) != directory_id {
        return None;
    }
    let raw_fd = fd.as_raw_fd();
    let paths = nix_store_paths()?;
    let bwrap = trusted_program(&paths, "bwrap")?;
    let shell = trusted_program(&paths, "sh")?;
    let env = trusted_program(&paths, "env")?;
    let executable = trusted_program(&paths, manager)?;
    let mut command = Command::new(bwrap);
    push_bwrap_sandbox_base(&mut command, &paths, &shell, &env, allow_net)?;
    command
        .arg("--bind-fd")
        .arg(raw_fd.to_string())
        .args(["/workspace", "--chdir", "/workspace", "--"])
        .arg(executable)
        .args(["run", name]);
    // Keep the exact directory open until the sandbox inherits its descriptor.
    unsafe {
        command.pre_exec(move || {
            if libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Some(command)
}

/// Supervisor run inside the live preview `bwrap` namespace: launches the
/// managed script detached from the control pipe and applies length-framed
/// sync scripts directly against `/workspace` so kernel `inotify` fires real
/// HMR events without ever touching `upper_dir` from outside the mount.
const LAYERED_PREVIEW_SUPERVISOR: &str = r#"
"$1" run "$2" </dev/null &
srv=$!
trap 'kill "$srv" 2>/dev/null || true; wait "$srv" 2>/dev/null || true' EXIT TERM INT
while IFS= read -r len; do
    [ -n "$len" ] || continue
    case "$len" in *[!0-9]*) continue ;; esac
    head -c "$len" | /bin/sh -eu || echo "sakti-preview-sync-error" >&2
done
"#;

fn layered_command(
    manager: &str,
    name: &str,
    base_path: &Path,
    upper_dir: &Path,
    work_dir: &Path,
    allow_net: bool,
) -> Option<Command> {
    if !valid_overlay_dir(base_path)
        || !valid_overlay_dir(upper_dir)
        || !valid_overlay_dir(work_dir)
        || base_path == upper_dir
        || base_path == work_dir
        || upper_dir == work_dir
    {
        return None;
    }
    let paths = nix_store_paths()?;
    let bwrap = trusted_program(&paths, "bwrap")?;
    let shell = trusted_program(&paths, "sh")?;
    let env = trusted_program(&paths, "env")?;
    let executable = trusted_program(&paths, manager)?;
    let mut command = Command::new(bwrap);
    push_bwrap_sandbox_base(&mut command, &paths, &shell, &env, allow_net)?;
    command
        .arg("--overlay-src")
        .arg(base_path)
        .arg("--overlay")
        .arg(upper_dir)
        .arg(work_dir)
        .args([
            "/workspace",
            "--chdir",
            "/workspace",
            "--",
            "/bin/sh",
            "-c",
            LAYERED_PREVIEW_SUPERVISOR,
            "sakti-preview",
        ])
        .arg(executable)
        .arg(name);
    Some(command)
}

fn spawn_child(mut command: Command, pipe_control: bool) -> Option<ChildRun> {
    let mut child = command
        .stdin(if pipe_control {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .ok()?;
    let control = child.stdin.take();
    let output = Arc::new(Mutex::new(VecDeque::with_capacity(OUTPUT_LIMIT)));
    let out = read_output(
        child.stdout.take().expect("piped stdout"),
        Arc::clone(&output),
    );
    let err = read_output(
        child.stderr.take().expect("piped stderr"),
        Arc::clone(&output),
    );
    Some(ChildRun {
        child,
        control,
        output,
        readers: [out, err],
    })
}

fn spawn(
    manager: &str,
    name: &str,
    cwd: &Path,
    directory_id: Option<&str>,
    allow_net: bool,
) -> Option<ChildRun> {
    if !valid_script_target(manager, name) || !cwd.is_absolute() || cwd.canonicalize().ok()? != cwd
    {
        return None;
    }
    let command = if let Some(directory_id) = directory_id {
        scoped_command(manager, name, cwd, directory_id, allow_net)?
    } else {
        let executable = std::env::split_paths(&std::env::var_os("PATH")?)
            .filter(|entry| entry.is_absolute())
            .map(|entry| entry.join(manager))
            .find(|entry| entry.is_file())?;
        let mut command = Command::new(executable);
        command
            .current_dir(cwd)
            .args(["run", name])
            .env("NO_COLOR", "1")
            .env("TERM", "dumb");
        command
    };
    spawn_child(command, false)
}

fn spawn_layered(
    manager: &str,
    name: &str,
    base_path: &Path,
    upper_dir: &Path,
    work_dir: &Path,
    allow_net: bool,
) -> Option<ChildRun> {
    if !valid_script_target(manager, name) {
        return None;
    }
    let command = layered_command(manager, name, base_path, upper_dir, work_dir, allow_net)?;
    spawn_child(command, true)
}

impl Children {
    fn retain(&mut self, id: &str, state: &Value) {
        if self.retained.len() == MAX_RETAINED {
            self.retained.pop_front();
        }
        self.retained.push_back((id.to_owned(), state.clone()));
    }

    fn call(&mut self, request: &Value) -> Option<Value> {
        let id = request["run_id"].as_str()?;
        if id.len() != 36 || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
            return None;
        }
        let op = request["operation"].as_str()?;
        if let Some((_, saved)) = self.retained.iter().find(|(saved, _)| saved == id) {
            return Some(json!({"snapshot": saved}));
        }
        match op {
            "start" | "start_scoped" => {
                if self.live.len() >= MAX_LIVE && !self.live.contains_key(id) {
                    return Some(json!({"error": "busy"}));
                }
                if !self.live.contains_key(id) {
                    let allow_net = request["allow_net"].as_bool().unwrap_or(false);
                    let run = spawn(
                        request["manager"].as_str()?,
                        request["name"].as_str()?,
                        Path::new(request["cwd"].as_str()?),
                        if op == "start_scoped" {
                            Some(request["directory_id"].as_str()?)
                        } else {
                            None
                        },
                        allow_net,
                    );
                    let Some(run) = run else {
                        return Some(json!({"error": "launch_failed"}));
                    };
                    self.live.insert(id.to_owned(), run);
                }
                Some(json!({"snapshot": snapshot("running", None, &self.live.get(id)?.output)}))
            }
            "start_layered" => {
                if self.live.len() >= MAX_LIVE && !self.live.contains_key(id) {
                    return Some(json!({"error": "busy"}));
                }
                if !self.live.contains_key(id) {
                    let allow_net = request["allow_net"].as_bool().unwrap_or(false);
                    let run = spawn_layered(
                        request["manager"].as_str()?,
                        request["name"].as_str()?,
                        Path::new(request["base_path"].as_str()?),
                        Path::new(request["upper_dir"].as_str()?),
                        Path::new(request["work_dir"].as_str()?),
                        allow_net,
                    );
                    let Some(run) = run else {
                        return Some(json!({"error": "launch_failed"}));
                    };
                    self.live.insert(id.to_owned(), run);
                }
                Some(json!({"snapshot": snapshot("running", None, &self.live.get(id)?.output)}))
            }
            "sync_layered" => {
                let script = request["script"].as_str()?;
                if script.is_empty() || script.len() > MAX_SYNC_BYTES {
                    return Some(json!({"error": "sync_failed"}));
                }
                let Some(run) = self.live.get_mut(id) else {
                    return Some(json!({"error": "sync_failed"}));
                };
                if exited(&run.child).ok()? {
                    return Some(json!({"error": "sync_failed"}));
                }
                let Some(control) = run.control.as_mut() else {
                    return Some(json!({"error": "sync_failed"}));
                };
                let frame = format!("{}\n{}", script.len(), script);
                if control.write_all(frame.as_bytes()).is_err() || control.flush().is_err() {
                    return Some(json!({"error": "sync_failed"}));
                }
                Some(json!({"snapshot": snapshot("running", None, &run.output)}))
            }
            "poll" | "stop" => {
                let Some(run) = self.live.get(id) else {
                    return Some(if op == "poll" {
                        json!({"snapshot": null})
                    } else {
                        json!({"error": "cleanup_failed"})
                    });
                };
                let completed = exited(&run.child).ok()?;
                if op == "poll" && !completed {
                    return Some(json!({"snapshot": snapshot("running", None, &run.output)}));
                }
                let stopped = cleanup(self.live.remove(id)?, completed);
                self.retain(id, &stopped);
                Some(json!({"snapshot": stopped}))
            }
            _ => None,
        }
    }
}

pub(super) unsafe extern "C" fn dispatch(
    input: *const u8,
    length: usize,
    output: *mut u8,
    capacity: usize,
) -> u32 {
    if input.is_null() || output.is_null() || length > MAX_DISPATCH_INPUT {
        return 0;
    }
    // Blood passes distinct buffers valid for this synchronous callback.
    let input = unsafe { std::slice::from_raw_parts(input, length) };
    let response = std::panic::catch_unwind(|| {
        let request = serde_json::from_slice(input).ok()?;
        let response = CHILDREN.lock().ok()?.call(&request)?;
        serde_json::to_vec(&response).ok()
    });
    let Ok(Some(bytes)) = response else { return 0 };
    if bytes.len() > capacity {
        return 0;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), output, bytes.len());
    }
    bytes.len() as u32
}

pub(super) fn shutdown() {
    if let Ok(mut children) = CHILDREN.lock() {
        for (_, run) in children.live.drain() {
            let _ = cleanup(run, false);
        }
        children.retained.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scoped_launch_rejects_a_stale_worktree_identity() {
        let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert!(scoped_command("npm", "test", &cwd, "0:0", false).is_none());
        assert!(spawn("npm", "test", &cwd, Some("0:0"), false).is_none());
    }

    #[test]
    fn layered_launch_rejects_invalid_and_overlapping_overlay_dirs() {
        let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
        assert!(layered_command("npm", "dev", &cwd, &cwd, &cwd, true).is_none());
        assert!(layered_command("npm", "dev", Path::new("/tmp/a:b"), &cwd, &cwd, false).is_none());
        assert!(layered_command("npm", "dev", Path::new("/tmp/a,b"), &cwd, &cwd, false).is_none());
        assert!(layered_command("npm", "dev", Path::new("relative"), &cwd, &cwd, false).is_none());
        assert!(spawn_layered("sh", "dev", &cwd, &cwd, &cwd, false).is_none());
    }

    #[test]
    fn sandbox_args_toggle_network_isolation_explicitly() {
        let paths = vec![PathBuf::from("/nix/store")];
        let mut isolated = Command::new("bwrap");
        push_bwrap_sandbox_base(
            &mut isolated,
            &paths,
            Path::new("/nix/store/sh"),
            Path::new("/nix/store/env"),
            false,
        )
        .unwrap();
        let iso_args: Vec<_> = isolated
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(iso_args.contains(&"--unshare-all".to_owned()));
        assert!(!iso_args.contains(&"--unshare-ipc".to_owned()));

        let mut networked = Command::new("bwrap");
        push_bwrap_sandbox_base(
            &mut networked,
            &paths,
            Path::new("/nix/store/sh"),
            Path::new("/nix/store/env"),
            true,
        )
        .unwrap();
        let net_args: Vec<_> = networked
            .get_args()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(!net_args.contains(&"--unshare-all".to_owned()));
        assert!(!net_args.contains(&"--unshare-net".to_owned()));
        assert!(net_args.contains(&"--unshare-pid".to_owned()));
        assert!(net_args.contains(&"--cap-drop".to_owned()));
    }

    #[test]
    #[ignore = "requires bubblewrap, user namespaces, and npm from Nix"]
    fn scoped_launch_runs_from_worktree_with_private_home() {
        let root = std::env::temp_dir().join(format!("sakti-scoped-script-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let worktree = root.join("worktree");
        std::fs::create_dir(&worktree).unwrap();
        let cwd = worktree.canonicalize().unwrap();
        let private = root.canonicalize().unwrap().join("private-marker");
        std::fs::write(&private, "outside the worktree").unwrap();
        let test = r#"test "$HOME" = /tmp && test "$PWD" = /workspace && test ! -e /private-marker && printf scoped > proof.txt"#;
        std::fs::write(
            cwd.join("package.json"),
            json!({"scripts": {"test": test}}).to_string(),
        )
        .unwrap();
        let stat = std::fs::metadata(&cwd).unwrap();
        let directory_id = format!("{}:{}", stat.dev(), stat.ino());
        let result = scoped_command("npm", "test", &cwd, &directory_id, false)
            .expect("the Nix test environment supplies bwrap and npm")
            .output()
            .unwrap();
        let proof = std::fs::read_to_string(cwd.join("proof.txt"));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(result.status.success(), "{:?}", result);
        assert_eq!(proof.unwrap(), "scoped");
    }

    #[test]
    #[ignore = "requires bubblewrap, ext4/persistent disk, and npm from Nix"]
    fn layered_preview_syncs_changes_live_without_restarting() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let root = home.join(format!(".sk-script-layered-{}", std::process::id()));
        let base = root.join("base");
        let upper = root.join("upper");
        let work = root.join("work");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::create_dir_all(&upper).unwrap();
        std::fs::create_dir_all(&work).unwrap();
        let watch = r#"printf v0 > app.txt; while [ "$(cat app.txt)" != "v1" ]; do sleep 0.05; done; echo LIVE_HMR_OK"#;
        std::fs::write(
            base.join("package.json"),
            json!({"scripts": {"dev": watch}}).to_string(),
        )
        .unwrap();
        let run_id = "11111111-1111-4111-8111-111111111111";
        let mut children = Children::default();
        let started = children
            .call(&json!({
                "operation": "start_layered",
                "run_id": run_id,
                "manager": "npm",
                "name": "dev",
                "base_path": base.canonicalize().unwrap(),
                "upper_dir": upper.canonicalize().unwrap(),
                "work_dir": work.canonicalize().unwrap(),
                "allow_net": true,
            }))
            .unwrap();
        assert_eq!(started["snapshot"]["state"], "running", "{started}");

        let synced = children
            .call(&json!({
                "operation": "sync_layered",
                "run_id": run_id,
                "script": "printf v1 > /workspace/.sk-tmp && mv -f /workspace/.sk-tmp /workspace/app.txt\n",
            }))
            .unwrap();
        assert_eq!(synced["snapshot"]["state"], "running", "{synced}");

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut saw_hmr = false;
        while Instant::now() < deadline {
            let polled = children
                .call(&json!({ "operation": "poll", "run_id": run_id }))
                .unwrap();
            if polled["snapshot"]["output"]
                .as_str()
                .is_some_and(|s| s.contains("LIVE_HMR_OK"))
            {
                saw_hmr = true;
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = children.call(&json!({ "operation": "stop", "run_id": run_id }));
        let _ = Command::new("chmod")
            .args(["-R", "u+rwx"])
            .arg(&root)
            .status();
        let _ = std::fs::remove_dir_all(&root);
        assert!(
            saw_hmr,
            "live preview did not observe synced write without restart"
        );
    }
}
