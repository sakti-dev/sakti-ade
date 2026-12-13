//! Extra restrictions on tool children only. Never create a process group,
//! detach, or admit anything to a second scope inside the managed Worker.
use super::{Failure, Result};
use std::{
    fs::File,
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
};
use tokio::process::Command;

// Linux Landlock UAPI up to ABI 3 (includes REFER and TRUNCATE). No grant for
// the real worktree, Git metadata, other generations, Host store or user home.
const HANDLED: u64 = (1 << 15) - 1;
const READ_FILE: u64 = 1 << 2;
const READ: u64 = READ_FILE | (1 << 3);
const WRITABLE: u64 =
    READ | (1 << 1) | (1 << 4) | (1 << 5) | (1 << 7) | (1 << 8) | (1 << 13) | (1 << 14);

pub(super) fn available() -> bool {
    // SAFETY: LANDLOCK_CREATE_RULESET_VERSION takes no attribute pointer.
    unsafe { libc::syscall(libc::SYS_landlock_create_ruleset, 0_usize, 0_usize, 1) >= 3 }
}

fn rules(pin: &File, source: &Path, home: &Path) -> Result<OwnedFd> {
    #[repr(C, packed)]
    struct Beneath {
        access: u64,
        fd: i32,
    }

    // SAFETY: the first u64 is the complete filesystem-only ruleset ABI.
    let handled = HANDLED;
    let fd = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &raw const handled,
            size_of::<u64>(),
            0,
        )
    };
    if fd < 0 {
        return Err(Failure::Unavailable);
    }
    // SAFETY: successful syscall transferred a newly opened ruleset fd.
    let ruleset = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    let root = File::open(source)?;
    let data = File::open(home)?;
    for (file, access) in [(pin, READ_FILE | 1), (&root, READ), (&data, WRITABLE)] {
        let spec = Beneath {
            access,
            fd: file.as_raw_fd(),
        };
        // SAFETY: the packed path-beneath attribute and both fds are live.
        if unsafe {
            libc::syscall(
                libc::SYS_landlock_add_rule,
                ruleset.as_raw_fd(),
                1,
                &raw const spec,
                0,
            )
        } != 0
        {
            return Err(Failure::Unavailable);
        }
    }
    Ok(ruleset)
}

pub(super) fn pin(command: &mut Command, binary: &File, root: &Path, home: &Path) -> Result<()> {
    restrict(command, Some(rules(binary, root, home)?));
    Ok(())
}

pub(super) fn local(command: &mut Command) {
    restrict(command, None);
}

const fn ins(code: u16, jt: u8, jf: u8, k: u32) -> libc::sock_filter {
    libc::sock_filter { code, jt, jf, k }
}

fn restrict(command: &mut Command, ruleset: Option<OwnedFd>) {
    let parent = std::process::id();
    // SAFETY: after fork only stack values and async-signal-safe kernel
    // operations; the optional ruleset remains live until exec.
    unsafe {
        command.pre_exec(move || {
            #[cfg(target_arch = "x86_64")]
            const ARCH: u32 = 0xc000003e;
            #[cfg(target_arch = "aarch64")]
            const ARCH: u32 = 0xc00000b7;
            #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
            const ARCH: u32 = 0;
            const DENY: u32 = 0x0005_0000 | libc::EPERM as u32;
            const ALLOW: u32 = 0x7fff_0000;
            // No new sockets or helpers. Allow Zig worker threads; libcs
            // using clone3 can fall back to clone on ENOSYS.
            let mut filter = [
                ins(0x20, 0, 0, 4), // arch
                ins(0x15, 1, 0, ARCH),
                ins(6, 0, 0, DENY),
                ins(0x20, 0, 0, 0),           // nr
                ins(0x35, 0, 1, 0x4000_0000), // x32
                ins(6, 0, 0, DENY),
                ins(0x15, 0, 1, libc::SYS_socket as u32),
                ins(6, 0, 0, DENY),
                ins(0x15, 0, 1, libc::SYS_io_uring_setup as u32),
                ins(6, 0, 0, DENY),
                #[cfg(target_arch = "x86_64")]
                ins(0x15, 0, 1, libc::SYS_fork as u32),
                #[cfg(target_arch = "x86_64")]
                ins(6, 0, 0, DENY),
                #[cfg(target_arch = "x86_64")]
                ins(0x15, 0, 1, libc::SYS_vfork as u32),
                #[cfg(target_arch = "x86_64")]
                ins(6, 0, 0, DENY),
                ins(0x15, 0, 1, libc::SYS_clone3 as u32),
                ins(6, 0, 0, 0x0005_0000 | libc::ENOSYS as u32),
                ins(0x15, 0, 3, libc::SYS_clone as u32),
                ins(0x20, 0, 0, 16), // args[0], clone flags
                ins(0x45, 1, 0, libc::CLONE_THREAD as u32),
                ins(6, 0, 0, DENY),
                ins(6, 0, 0, ALLOW),
            ];
            let program = libc::sock_fprog {
                len: filter.len() as u16,
                filter: filter.as_mut_ptr(),
            };
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                || libc::getppid() as u32 != parent
                || libc::syscall(libc::SYS_close_range, 3_u32, u32::MAX, 4_u32) != 0
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || ruleset.as_ref().is_some_and(|fd| {
                    libc::syscall(libc::SYS_landlock_restrict_self, fd.as_raw_fd(), 0) != 0
                })
                || libc::prctl(
                    libc::PR_SET_SECCOMP,
                    libc::SECCOMP_MODE_FILTER,
                    &raw const program,
                ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}
