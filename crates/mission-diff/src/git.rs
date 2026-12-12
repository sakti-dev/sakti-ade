//! A single monotonic deadline covers all Git commands, including pipe reads.
use std::{
    ffi::OsStr,
    io::{self, Read},
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::Path,
    process::{Child, ChildStdout, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use crate::DiffError::{self, GitFailed, TimedOut};

pub(crate) struct Git<'a> {
    pub root: &'a Path,
    pub deadline: Instant,
}

pub(crate) struct Capture {
    pub bytes: Vec<u8>,
    pub clipped: bool,
    pub status: Option<ExitStatus>,
}

impl Git<'_> {
    pub fn check(&self) -> Result<(), DiffError> {
        if Instant::now() >= self.deadline {
            Err(TimedOut)
        } else {
            Ok(())
        }
    }

    /// Nonzero status is meaningful for probes (absent ref/config/object).
    pub fn probe(&self, args: &[&str]) -> Result<Option<Vec<u8>>, DiffError> {
        let out = self.run(args, None, 64 * 1024)?;
        if out.clipped {
            return Err(GitFailed);
        }
        match out.status.and_then(|s| s.code()) {
            Some(0) => Ok(Some(out.bytes)),
            Some(1 | 128) => Ok(None),
            _ => Err(GitFailed),
        }
    }

    pub fn capture(
        &self,
        args: &[&str],
        path: Option<&OsStr>,
        cap: usize,
    ) -> Result<Capture, DiffError> {
        let out = self.run(args, path, cap)?;
        if out.clipped || out.status.is_some_and(|s| s.success()) {
            Ok(out)
        } else {
            Err(GitFailed)
        }
    }

    pub fn check_config(&self) -> Result<(), DiffError> {
        // Worktree comparisons can run clean filters even with textconv disabled.
        // Reject such repositories rather than execute arbitrary project commands.
        let out = self.run(
            &[
                "config",
                "--name-only",
                "--get-regexp",
                r"^(filter\.|core\.alternaterefscommand$|extensions\.partialclone$|remote\..*\.promisor$)",
            ],
            None,
            4096,
        )?;
        if out.status.and_then(|s| s.code()) == Some(1) && out.bytes.is_empty() {
            Ok(())
        } else {
            Err(GitFailed)
        }
    }

    fn run(&self, args: &[&str], path: Option<&OsStr>, cap: usize) -> Result<Capture, DiffError> {
        self.check()?;
        let path_env = std::env::var_os("PATH").ok_or(GitFailed)?;
        let trusted = std::env::split_paths(&path_env)
            .filter(|dir| dir.is_absolute())
            .collect::<Vec<_>>();
        if trusted.is_empty() {
            return Err(GitFailed);
        }
        let search = std::env::join_paths(trusted).map_err(|_| GitFailed)?;
        let mut cmd = Command::new("git");
        cmd.current_dir(self.root)
            .env_clear()
            .env("PATH", search)
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_ATTR_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_LITERAL_PATHSPECS", "1")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_ALLOW_PROTOCOL", "")
            .args(["--no-pager", "--no-optional-locks"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .process_group(0);
        for setting in [
            "core.hooksPath=/dev/null",
            "core.fsmonitor=false",
            "core.untrackedCache=false",
            "core.splitIndex=false",
            "core.attributesFile=/dev/null",
            "core.excludesFile=/dev/null",
            "core.quotePath=true",
            "gc.auto=0",
            "maintenance.auto=false",
            "submodule.recurse=false",
            "diff.autoRefreshIndex=false",
            "diff.renames=false",
            "diff.orderFile=/dev/null",
            "color.ui=false",
        ] {
            cmd.args(["-c", setting]);
        }
        cmd.args(args);
        if let Some(name) = path {
            cmd.arg(name);
        }
        // Even a small output may require Git to examine a very large blob.
        // SAFETY: only async-signal-safe rlimit calls and errno access after fork.
        unsafe {
            cmd.pre_exec(|| {
                let mut limit = libc::rlimit {
                    rlim_cur: 0,
                    rlim_max: 0,
                };
                if libc::getrlimit(libc::RLIMIT_AS, &mut limit) != 0 {
                    return Err(io::Error::last_os_error());
                }
                limit.rlim_cur = limit.rlim_cur.min(1024 * 1024 * 1024);
                if libc::setrlimit(libc::RLIMIT_AS, &limit) != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }

        let mut child = cmd.spawn().map_err(|_| GitFailed)?;
        let result = self.drain(&mut child, cap);
        if !matches!(&result, Ok(out) if out.status.is_some()) {
            stop(&mut child);
        }
        self.check()?;
        result
    }

    fn drain(&self, child: &mut Child, cap: usize) -> Result<Capture, DiffError> {
        let mut pipe = child.stdout.take().ok_or(GitFailed)?;
        nonblocking(&pipe)?;
        let mut bytes = Vec::new();
        let mut buf = [0; 16384];
        loop {
            self.check()?;
            match pipe.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let take = n.min(cap - bytes.len());
                    bytes.extend_from_slice(&buf[..take]);
                    if take < n {
                        return Ok(Capture {
                            bytes,
                            clipped: true,
                            status: None,
                        });
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => self.wait_for_data(&pipe)?,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(GitFailed),
            }
        }
        // Do not reap before EOF: a descendant might still own the pipe and
        // the original process group must remain addressable for cancellation.
        loop {
            self.check()?;
            if let Some(status) = child.try_wait().map_err(|_| GitFailed)? {
                return Ok(Capture {
                    bytes,
                    clipped: false,
                    status: Some(status),
                });
            }
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn wait_for_data(&self, pipe: &ChildStdout) -> Result<(), DiffError> {
        let mut fd = libc::pollfd {
            fd: pipe.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let left = self.deadline.saturating_duration_since(Instant::now());
        let millis = left.as_millis().clamp(1, 25) as i32;
        // SAFETY: fd is a valid single pollfd and pipe is alive for this call.
        if unsafe { libc::poll(&mut fd, 1, millis) } < 0
            && io::Error::last_os_error().kind() != io::ErrorKind::Interrupted
        {
            return Err(GitFailed);
        }
        Ok(())
    }
}

fn nonblocking(pipe: &ChildStdout) -> Result<(), DiffError> {
    let fd = pipe.as_raw_fd();
    // SAFETY: the private pipe remains open; F_GETFL has no third argument.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    // SAFETY: F_SETFL takes an integer flag set on this same descriptor.
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        Err(GitFailed)
    } else {
        Ok(())
    }
}

fn stop(child: &mut Child) {
    // SAFETY: spawn used process_group(0) and this child is not yet reaped.
    unsafe {
        libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL);
    }
    for _ in 0..100 {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => break,
            Ok(None) => thread::sleep(Duration::from_millis(1)),
        }
    }
}
