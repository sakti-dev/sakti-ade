//! Dedicated process group per launch. On Linux forbid detaching from that group and
//! reap adopted descendants by group, never stealing a different job's exit status.
use sakti_runtime_contract::RunErrorCode as Code;
use std::{io, process::Stdio, time::Duration};
use tokio::process::{Child, Command};
#[cfg(target_os = "linux")]
fn contain(cmd: &mut Command) -> io::Result<()> {
    // SAFETY: prctl sets a boolean for this host; normal Tokio child handles still reap their pid.
    if unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    cmd.process_group(0);
    // SAFETY: only stack data and async-signal-safe kernel calls between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            // Reject alternative syscall ABIs (including x32) as well as normal job-control syscalls.
            #[cfg(target_arch = "x86_64")]
            const ARCH: u32 = 0xc000003e;
            #[cfg(target_arch = "aarch64")]
            const ARCH: u32 = 0xc00000b7;
            #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
            const ARCH: u32 = 0;
            const fn ins(code: u16, jt: u8, jf: u8, k: u32) -> libc::sock_filter {
                libc::sock_filter { code, jt, jf, k }
            }
            const DENY: u32 = 0x0005_0000 | libc::EPERM as u32;
            let mut f = [
                ins(0x20, 0, 0, 4),
                ins(0x15, 1, 0, ARCH),
                ins(6, 0, 0, DENY),
                ins(0x20, 0, 0, 0),
                ins(0x35, 0, 1, 0x40000000),
                ins(6, 0, 0, DENY),
                ins(0x15, 3, 0, libc::SYS_setpgid as u32),
                ins(0x15, 2, 0, libc::SYS_setsid as u32),
                ins(0x15, 1, 0, libc::SYS_setns as u32),
                ins(6, 0, 0, 0x7fff0000),
                ins(6, 0, 0, DENY),
            ];
            let prog = libc::sock_fprog {
                len: f.len() as u16,
                filter: f.as_mut_ptr(),
            };
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(
                    libc::PR_SET_SECCOMP,
                    libc::SECCOMP_MODE_FILTER,
                    &prog as *const libc::sock_fprog,
                ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(())
}
#[cfg(not(target_os = "linux"))]
fn contain(_: &mut Command) -> io::Result<()> {
    Err(io::Error::other("process containment unavailable"))
}
pub(super) struct Tree {
    pub child: Child,
    group: i32,
}
impl Tree {
    pub fn spawn(mut cmd: Command) -> Result<Self, Code> {
        contain(&mut cmd).map_err(|_| Code::Unavailable)?;
        let child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|_| Code::Unavailable)?;
        let group = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .filter(|n| *n > 1)
            .ok_or(Code::Protocol)?;
        Ok(Self { child, group })
    }
    pub async fn reap(mut self) -> Result<(), Code> {
        let pg = self.group;
        // SAFETY: negative group targets only this invocation.
        unsafe {
            libc::kill(-pg, libc::SIGKILL);
        }
        self.child.wait().await.map_err(|_| Code::Protocol)?;
        loop {
            // Adoption completes when each intermediate parent exits. All jobs remain in this process group.
            let rc = unsafe { libc::waitpid(-pg, std::ptr::null_mut(), libc::WNOHANG) };
            if rc > 0 {
                continue;
            }
            if rc < 0 {
                match io::Error::last_os_error().raw_os_error() {
                    Some(libc::ECHILD) => break,
                    Some(libc::EINTR) => continue,
                    _ => return Err(Code::Protocol),
                }
            }
            unsafe {
                libc::kill(-pg, libc::SIGKILL);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        self.group = 0;
        Ok(())
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        if self.group > 1 {
            unsafe {
                libc::kill(-self.group, libc::SIGKILL);
            }
        }
    }
}
