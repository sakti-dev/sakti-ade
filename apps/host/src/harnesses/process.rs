//! Dedicated process group per launch. On Linux forbid detaching from that group and
//! reap adopted descendants by group, never stealing a different job's exit status.
#[path = "process/gate.rs"]
mod gate;
#[path = "process/scopes.rs"]
pub(crate) mod scopes;
#[path = "process/systemd.rs"]
mod systemd;
use scopes::Scope;
pub(crate) use scopes::worker_scope_available;
pub(crate) use scopes::{recover_owned_scopes, worker_scope_proven_empty};
use std::path::Path;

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
pub(crate) struct Tree {
    pub child: Child,
    group: i32,
    scope: Option<Scope>,
}

impl Tree {
    pub fn spawn(cmd: Command) -> Result<Self, Code> {
        Self::launch(cmd, None)
    }

    pub(crate) fn managed(
        cmd: Command,
        root: &Path,
        operation: Option<&str>,
    ) -> Result<Self, Code> {
        // A scoped failure is terminal, including during candidate preflight.
        // Cancelled is already a non-retryable result on both existing ports.
        match Scope::begin(root, operation) {
            Ok(None) => Self::spawn(cmd),
            Ok(Some(scope)) => Self::launch(cmd, Some(scope)),
            Err(_) => {
                tracing::error!(event = "worker_containment_recovery_required");
                Err(Code::Cancelled)
            }
        }
    }

    fn launch(mut cmd: Command, mut scope: Option<Scope>) -> Result<Self, Code> {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let spawned = contain(&mut cmd).and_then(|()| match &mut scope {
            Some(active) => gate::spawn(cmd, active),
            None => cmd.spawn(),
        });
        let child = match spawned {
            Ok(child) => child,
            Err(_) => {
                if let Some(active) = scope {
                    active.block();
                    let _ = active.close();
                    return Err(Code::Cancelled);
                }
                return Err(Code::Unavailable);
            }
        };
        let group = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .filter(|n| *n > 1)
            .ok_or(Code::Protocol)?;
        Ok(Self {
            child,
            group,
            scope,
        })
    }

    pub(crate) fn verify(&self) -> Result<(), Code> {
        if let Some(active) = &self.scope
            && (self.child.id() != Some(self.group as u32)
                || active.verify(self.group as u32).is_err()
                || gate::owned(self.group as u32).is_err())
        {
            active.block();
            return Err(Code::Cancelled);
        }
        Ok(())
    }

    fn kill_live(&self) {
        if self.group > 1 && self.child.id() == Some(self.group as u32) {
            // SAFETY: only the unreaped direct child owns this live group.
            unsafe {
                libc::kill(-self.group, libc::SIGKILL);
            }
        }
    }

    pub async fn reap(mut self) -> Result<(), Code> {
        let pg = self.group;
        self.kill_live();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        tokio::time::timeout_at(deadline, self.child.wait())
            .await
            .map_err(|_| Code::Timeout)?
            .map_err(|_| Code::Protocol)?;
        loop {
            // Adoption completes as each intermediate parent exits. Never
            // signal a recycled group after the last child has been reaped.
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
            if tokio::time::Instant::now() >= deadline {
                return Err(Code::Timeout);
            }
            // SAFETY: waitpid returned 0, so we still own a child in this group.
            unsafe {
                libc::kill(-pg, libc::SIGKILL);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        self.group = 0;
        if let Some(scope) = self.scope.take() {
            scope.close().map_err(|_| Code::Cancelled)?;
        }
        Ok(())
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        if self.group < 2 {
            return;
        }
        self.kill_live();
        // A dropped adapter future has no async finally block. Drain this
        // group only; never mark a scope clean on timeout or a wait error.
        let end = std::time::Instant::now() + Duration::from_millis(350);
        while std::time::Instant::now() < end {
            match self.child.try_wait() {
                Err(_) => break,
                Ok(None) => {}
                Ok(Some(_)) => {
                    // SAFETY: the direct child is already reaped. Only adopted
                    // children from this process group are eligible.
                    let rc =
                        unsafe { libc::waitpid(-self.group, std::ptr::null_mut(), libc::WNOHANG) };
                    if rc > 0 {
                        continue;
                    }
                    if rc < 0 {
                        if io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD) {
                            if let Some(scope) = self.scope.take() {
                                let _ = scope.close();
                            }
                            return;
                        }
                        break;
                    }
                    // SAFETY: waitpid just proved a child is still present.
                    unsafe {
                        libc::kill(-self.group, libc::SIGKILL);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Some(scope) = self.scope.take() {
            scope.block();
        }
    }
}
