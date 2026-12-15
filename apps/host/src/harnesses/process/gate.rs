//! The actual child waits in pre_exec. Command::spawn waits for exec as
//! usual; a separate admission thread, not the spawn caller, services it.
//! Both pipes are CLOEXEC. There is no shell, helper PID or argv rewriting.
use super::scopes::{Scope, uncertain};
use std::{
    io::{self, Read, Write},
    os::fd::AsRawFd,
    thread,
};
use tokio::process::{Child, Command};

pub(super) fn owned(pid: u32) -> io::Result<()> {
    alive(pid)?;
    // SAFETY: query only. This is a launch-event invariant, not cleanup authority.
    if unsafe { libc::getpgid(pid as i32) } != pid as i32 {
        return Err(uncertain());
    }
    Ok(())
}

pub(super) fn alive(pid: u32) -> io::Result<()> {
    if !(2..=i32::MAX as u32).contains(&pid) {
        return Err(uncertain());
    }
    // SAFETY: query-only; WNOWAIT leaves the wait status with Tokio's Child.
    unsafe {
        let mut state: libc::siginfo_t = std::mem::zeroed();
        if libc::waitid(
            libc::P_PID,
            pid,
            &mut state,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        ) != 0
            || state.si_pid() != 0
        {
            return Err(uncertain());
        }
    }
    Ok(())
}

pub(super) fn spawn(mut cmd: Command, scope: &mut Scope) -> io::Result<Child> {
    let (mut read_pid, send_pid) = io::pipe()?;
    let (gate, mut approve) = io::pipe()?;
    if [
        read_pid.as_raw_fd(),
        send_pid.as_raw_fd(),
        gate.as_raw_fd(),
        approve.as_raw_fd(),
    ]
    .iter()
    .any(|fd| *fd <= 2)
    {
        return Err(uncertain());
    }
    let host = std::process::id();
    let writer = approve.as_raw_fd();
    // SAFETY: after fork use only stack values and async-signal-safe Linux
    // operations. Close the child's copy of the approval writer. Parent death
    // before binding, EOF, timeout or any interrupted call denies exec.
    unsafe {
        cmd.pre_exec(move || {
            let mut saved: libc::c_int = 0;
            let pid = libc::getpid().to_ne_bytes();
            let mut byte = 0u8;
            let mut poll = libc::pollfd {
                fd: gate.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            if libc::close(writer) != 0
                || libc::prctl(libc::PR_GET_PDEATHSIG, &mut saved, 0, 0, 0) != 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                || libc::getppid() as u32 != host
                || libc::write(send_pid.as_raw_fd(), pid.as_ptr().cast(), 4) != 4
                || libc::poll(&mut poll, 1, 7000) != 1
                || libc::read(gate.as_raw_fd(), (&raw mut byte).cast(), 1) != 1
                || byte != 1
                || libc::getppid() as u32 != host
                || libc::prctl(libc::PR_SET_PDEATHSIG, saved, 0, 0, 0) != 0
            {
                return Err(io::Error::from_raw_os_error(libc::ECANCELED));
            }
            Ok(())
        });
    }
    thread::scope(|threads| {
        let admission = thread::Builder::new().spawn_scoped(threads, move || {
            let mut buffer = [0; 4];
            read_pid.read_exact(&mut buffer)?;
            let pid = u32::from_ne_bytes(buffer);
            owned(pid)?;
            scope.admit(pid)?;
            owned(pid)?;
            approve.write_all(&[1])?;
            Ok::<_, io::Error>(pid)
        })?;
        let result = cmd.spawn();
        // If fork or an earlier pre_exec failed, this releases send_pid.
        drop(cmd);
        let expected = admission.join().map_err(|_| uncertain())??;
        let child = result?;
        if child.id() != Some(expected) {
            return Err(uncertain());
        }
        Ok(child)
    })
}
