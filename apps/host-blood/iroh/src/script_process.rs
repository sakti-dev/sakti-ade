//! Native child ownership for the Blood script lifecycle service.

use std::{
    collections::{HashMap, VecDeque},
    fs::OpenOptions,
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{MetadataExt, OpenOptionsExt},
            process::CommandExt,
        },
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, LazyLock, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

const OUTPUT_LIMIT: usize = 24 * 1024;
const MAX_LIVE: usize = 32;
const MAX_RETAINED: usize = 128;

type Output = Arc<Mutex<VecDeque<u8>>>;

struct ChildRun {
    child: Child,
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

fn scoped_command(manager: &str, name: &str, cwd: &Path, directory_id: &str) -> Option<Command> {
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
    let paths: Vec<_> = std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|path| path.is_absolute())
        .filter_map(|path| path.canonicalize().ok())
        .filter(|path| path.starts_with("/nix/store"))
        .collect();
    let bwrap = trusted_program(&paths, "bwrap")?;
    let shell = trusted_program(&paths, "sh")?;
    let env = trusted_program(&paths, "env")?;
    let executable = trusted_program(&paths, manager)?;
    let path = std::env::join_paths(&paths).ok()?;
    let mut command = Command::new(bwrap);
    command
        .env_clear()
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
            "--bind-fd",
        ])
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

fn spawn(manager: &str, name: &str, cwd: &Path, directory_id: Option<&str>) -> Option<ChildRun> {
    if !matches!(manager, "npm" | "pnpm" | "yarn" | "bun")
        || name.is_empty()
        || name.len() > 96
        || name.starts_with('-')
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b":_.-".contains(&byte))
        || !cwd.is_absolute()
        || cwd.canonicalize().ok()? != cwd
    {
        return None;
    }
    let mut command = if let Some(directory_id) = directory_id {
        scoped_command(manager, name, cwd, directory_id)?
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
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .ok()?;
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
        output,
        readers: [out, err],
    })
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
                    let run = spawn(
                        request["manager"].as_str()?,
                        request["name"].as_str()?,
                        Path::new(request["cwd"].as_str()?),
                        if op == "start_scoped" {
                            Some(request["directory_id"].as_str()?)
                        } else {
                            None
                        },
                    );
                    let Some(run) = run else {
                        return Some(json!({"error": "launch_failed"}));
                    };
                    self.live.insert(id.to_owned(), run);
                }
                Some(json!({"snapshot": snapshot("running", None, &self.live.get(id)?.output)}))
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
    if input.is_null() || output.is_null() || length > 16 * 1024 {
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
        assert!(scoped_command("npm", "test", &cwd, "0:0").is_none());
        assert!(spawn("npm", "test", &cwd, Some("0:0")).is_none());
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
        let result = scoped_command("npm", "test", &cwd, &directory_id)
            .expect("the Nix test environment supplies bwrap and npm")
            .output()
            .unwrap();
        let proof = std::fs::read_to_string(cwd.join("proof.txt"));
        std::fs::remove_dir_all(&root).unwrap();
        assert!(result.status.success(), "{:?}", result);
        assert_eq!(proof.unwrap(), "scoped");
    }
}
