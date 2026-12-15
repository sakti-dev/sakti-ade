//! cgroup.events excludes zombies. Linux retains an exited task's v2
//! membership until wait, appending " (deleted)" after directory removal
//! (Documentation/admin-guide/cgroup-v2.rst, "Organizing Processes").
//! Only after verified drain and the direct Child wait do we collect *our*
//! adopted children from this fresh launch's exact path. Do not rely on
//! /proc/.../children: a concurrent exit can cause it to skip entries.
use super::scopes::uncertain;
use std::{
    fs, io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
    thread,
    time::{Duration, Instant},
};

fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if matches!(e.raw_os_error(), Some(libc::ENOENT | libc::ESRCH)) => Ok(None),
        Err(e) => Err(e),
    }
}

fn matches(dir: &Path, expected: &[u8], removed: &[u8]) -> io::Result<bool> {
    Ok(read(&dir.join("cgroup"))?.is_some_and(|m| m == expected || m == removed))
}

fn parent(dir: &Path) -> io::Result<Option<u32>> {
    let Some(status) = read(&dir.join("status"))? else {
        return Ok(None);
    };
    status
        .split(|b| *b == b'\n')
        .find_map(|line| line.strip_prefix(b"PPid:\t"))
        .and_then(|pid| std::str::from_utf8(pid).ok())
        .and_then(|pid| pid.parse().ok())
        .map(Some)
        .ok_or_else(uncertain)
}

fn wait_member(pid: i32, dir: &Path, expected: &[u8], removed: &[u8]) -> io::Result<()> {
    // SAFETY: request a stable reference to this task, not a signal target.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if fd < 0 {
        return match io::Error::last_os_error().raw_os_error() {
            Some(libc::ESRCH) => Ok(()),
            _ => Err(uncertain()),
        };
    }
    // SAFETY: the successful pidfd_open transferred ownership of one new fd.
    let fd = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    if !matches(dir, expected, removed)? || parent(dir)? != Some(std::process::id()) {
        return Ok(());
    }
    // SAFETY: wait only on this pinned child, never a process group or all
    // children. The kernel also checks parentage. WNOHANG handles an exit
    // still transitioning to a waitable zombie; the next scan retries.
    let rc = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(
            libc::P_PIDFD,
            fd.as_raw_fd() as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::__WALL,
        )
    };
    if rc < 0
        && !matches!(
            io::Error::last_os_error().raw_os_error(),
            Some(libc::EINTR | libc::ECHILD)
        )
    {
        return Err(uncertain());
    }
    Ok(())
}

pub(super) fn drain(group: &str, recovery: bool) -> io::Result<()> {
    let expected = format!("0::{group}\n");
    let removed = format!("0::{group} (deleted)\n");
    let end = Instant::now() + Duration::from_secs(2);
    // A verified empty scope cannot create more children. Repeat until all
    // in-flight exit/reparent transitions and waitable entries are gone.
    loop {
        let mut pending = false;
        for entry in fs::read_dir("/proc")? {
            if Instant::now() >= end {
                return Err(uncertain());
            }
            let entry = entry?;
            let Ok(pid) = entry.file_name().to_string_lossy().parse::<i32>() else {
                continue;
            };
            if pid <= 1 || pid as u32 == std::process::id() {
                continue;
            }
            let dir = entry.path();
            if !matches(&dir, expected.as_bytes(), removed.as_bytes())? {
                continue;
            }
            if parent(&dir)? == Some(std::process::id()) {
                wait_member(pid, &dir, expected.as_bytes(), removed.as_bytes())?;
                pending = true;
            } else if !recovery {
                // The live launch set PR_SET_CHILD_SUBREAPER before fork.
                // Its descendants can still be in the process of adoption.
                pending = true;
            }
            // After Host death, init or an outer subreaper owns any orphan
            // wait statuses; the restarted Host must not demand or take them.
        }
        if !pending {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(5));
    }
}
