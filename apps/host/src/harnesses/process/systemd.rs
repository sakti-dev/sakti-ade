//! Only the local user manager, exact generated transient scopes, and cgroup v2.
//! No provider args, caller-selected unit names, provider environment or secrets.
use super::scopes::{Live, Manager, Receipt, uncertain};
use std::{
    fs,
    io::{self, Read, Write},
    os::unix::{
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawFd, FromRawFd, OwnedFd},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub(super) struct Systemd;

fn tool(name: &str) -> io::Result<PathBuf> {
    ["/run/current-system/sw/bin", "/usr/bin"]
        .iter()
        .map(|dir| Path::new(dir).join(name))
        .find(|p| {
            p.metadata()
                .is_ok_and(|m| m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0)
        })
        .ok_or_else(uncertain)
}

fn run(name: &str, args: &[&str]) -> io::Result<String> {
    // SAFETY: read own UID, never accept a remote or provider-supplied bus address.
    let runtime = format!("/run/user/{}", unsafe { libc::geteuid() });
    let parent = std::process::id();
    let mut cmd = Command::new(tool(name)?);
    // SAFETY: a bounded user-manager helper must not continue an admission
    // after losing this Host. No allocation between fork and exec.
    unsafe {
        cmd.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) != 0
                || libc::getppid() as u32 != parent
            {
                return Err(io::Error::from_raw_os_error(libc::ECANCELED));
            }
            Ok(())
        });
    }
    let mut child = cmd
        .env_clear()
        .env("XDG_RUNTIME_DIR", runtime)
        .env("LC_ALL", "C")
        .current_dir("/")
        .args(["--user", "--no-pager"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let end = Instant::now() + Duration::from_millis(750);
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => break,
            Ok(Some(_)) => return Err(uncertain()),
            Ok(None) if Instant::now() < end => thread::sleep(Duration::from_millis(4)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(uncertain());
            }
        }
    }
    let mut result = String::new();
    child
        .stdout
        .take()
        .ok_or_else(uncertain)?
        .take(4097)
        .read_to_string(&mut result)?;
    if result.len() > 4096 {
        return Err(uncertain());
    }
    Ok(result)
}

fn cgroup(path: &str) -> io::Result<PathBuf> {
    if !path.starts_with('/') || path.contains("..") || path.contains("//") || path == "/" {
        return Err(uncertain());
    }
    let p = PathBuf::from(format!("/sys/fs/cgroup{path}"));
    if p.canonicalize()? != p {
        return Err(uncertain());
    }
    Ok(p)
}

fn membership(pid: u32, group: &str) -> io::Result<()> {
    if pid < 2
        || pid == std::process::id()
        || fs::read_to_string(format!("/proc/{pid}/cgroup"))?.trim() != format!("0::{group}")
    {
        return Err(uncertain());
    }
    Ok(())
}

fn populated(dir: &Path) -> io::Result<bool> {
    let events = fs::read_to_string(dir.join("cgroup.events"))?;
    match events.lines().find_map(|l| l.strip_prefix("populated ")) {
        Some("0") => Ok(false),
        Some("1") => Ok(true),
        _ => Err(uncertain()),
    }
}

fn delegated() -> io::Result<String> {
    let manager = run(
        "systemctl",
        &[
            "show",
            "--property=ControlGroup",
            "--value",
            "--",
            "-.slice",
        ],
    )?;
    let path = manager.trim();
    cgroup(path)?;
    Ok(path.into())
}

fn show(r: &Receipt, pid: Option<u32>) -> io::Result<Live> {
    let props = run(
        "systemctl",
        &[
            "show",
            "--property=Id,LoadState,ActiveState,Transient,Slice,InvocationID,ControlGroup",
            &r.unit,
        ],
    )?;
    let get = |key: &str| {
        let mut values = props.lines().filter_map(|line| line.strip_prefix(key));
        let value = values.next().ok_or_else(uncertain)?;
        if value.is_empty() || values.next().is_some() {
            return Err(uncertain());
        }
        Ok(value)
    };
    if get("Id=")? != r.unit
        || get("Slice=")? != r.slice()
        || get("Transient=")? != "yes"
        || get("LoadState=")? != "loaded"
        || (pid.is_some() && get("ActiveState=")? != "active")
    {
        return Err(uncertain());
    }
    let group = get("ControlGroup=")?;
    if group != format!("{}/{}/{}", delegated()?, r.slice(), r.unit) {
        return Err(uncertain());
    }
    let dir = cgroup(group)?;
    let own = fs::read_to_string("/proc/self/cgroup")?;
    let own = own.trim().strip_prefix("0::").ok_or_else(uncertain)?;
    if Path::new(own).starts_with(group) {
        return Err(uncertain());
    }
    if let Some(pid) = pid {
        membership(pid, group)?;
    }
    let live = Live {
        invocation: get("InvocationID=")?.to_owned(),
        group: group.into(),
        populated: populated(&dir)?,
    };
    if r.invocation.is_some() && !r.matches(&live) {
        return Err(uncertain());
    }
    Ok(live)
}

fn absent(r: &Receipt) -> io::Result<bool> {
    // Never treat failure of show, or an empty /proc listing, as absence.
    let output = run(
        "systemctl",
        &[
            "list-units",
            "--all",
            "--no-legend",
            "--full",
            "--plain",
            &r.unit,
        ],
    )?;
    if !output.trim().is_empty() {
        return Ok(false);
    }
    if let Some(group) = &r.group {
        let path = PathBuf::from(format!("/sys/fs/cgroup{group}"));
        if path.try_exists()? && populated(&cgroup(group)?)? {
            return Err(uncertain());
        }
    }
    Ok(true)
}

impl Manager for Systemd {
    fn available(&self) -> bool {
        if tool("busctl").is_err() || !Path::new("/sys/fs/cgroup/cgroup.controllers").exists() {
            return false;
        }
        // A reachable bus without a delegated user subtree is not sufficient.
        delegated()
            .and_then(|group| cgroup(&group))
            .and_then(|dir| {
                fs::OpenOptions::new()
                    .write(true)
                    .open(dir.join("cgroup.procs"))
            })
            .is_ok()
    }

    fn start(&self, r: &Receipt, pid: u32) -> io::Result<()> {
        let job = run(
            "busctl",
            &[
                "--timeout=1",
                "--allow-interactive-authorization=no",
                "call",
                "org.freedesktop.systemd1",
                "/org/freedesktop/systemd1",
                "org.freedesktop.systemd1.Manager",
                "StartTransientUnit",
                "ssa(sv)a(sa(sv))",
                &r.unit,
                "fail",
                "3",
                "PIDs",
                "au",
                "1",
                &pid.to_string(),
                "Slice",
                "s",
                &r.slice(),
                "CollectMode",
                "s",
                "inactive-or-failed",
                "0",
            ],
        )?;
        if !job.starts_with("o \"/org/freedesktop/systemd1/job/") {
            return Err(uncertain());
        }
        // Returning a job path does not mean the migration succeeded.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Ok(live) = show(r, Some(pid))
                && live.populated
            {
                // Before exec no descendant can legitimately exist yet.
                let members = fs::read_to_string(cgroup(&live.group)?.join("cgroup.procs"))?;
                if members.trim() != pid.to_string() {
                    return Err(uncertain());
                }
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(uncertain());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    fn inspect(&self, r: &Receipt, pid: Option<u32>) -> io::Result<Option<Live>> {
        match show(r, pid) {
            Ok(live) => Ok(Some(live)),
            Err(e) if pid.is_none() => {
                // A just-drained scope can be between removing its cgroup
                // and GC. Require a successful exact-name query, not a
                // missing file or a nonzero systemctl status.
                for _ in 0..3 {
                    if absent(r)? {
                        return Ok(None);
                    }
                    thread::sleep(Duration::from_millis(20));
                }
                Err(e)
            }
            Err(e) => Err(e),
        }
    }

    fn kill(&self, r: &Receipt) -> io::Result<()> {
        let group = r.group.as_deref().ok_or_else(uncertain)?;
        let dir = cgroup(group)?;
        let identity = dir.metadata()?.ino();
        let deadline = Instant::now() + Duration::from_millis(1400);
        // Pin the kernel object *before* re-reading invocation identity.
        // Never issue StopUnit on a name that could have been recycled.
        let kill = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(dir.join("cgroup.kill"));
        let current = || -> io::Result<bool> {
            let Some(live) = self.inspect(r, None)? else {
                return Ok(false);
            };
            if !r.matches(&live) || dir.metadata()?.ino() != identity {
                return Err(uncertain());
            }
            Ok(live.populated)
        };
        if let Ok(mut pinned) = kill {
            if current()? {
                pinned.write_all(b"1")?;
            }
            return Ok(());
        }
        // Some user subtrees delegate cgroup.procs but not cgroup.kill.
        // Pin *current* members, revalidate the whole scope and each target.
        // No Delegate=yes: an unexpected child cgroup holds recovery closed.
        while current()? {
            let members = fs::read_to_string(dir.join("cgroup.procs"))?;
            let mut pinned = Vec::new();
            for line in members.lines() {
                let pid = line.parse::<i32>().map_err(|_| uncertain())?;
                if pid <= 1 || pid as u32 == std::process::id() || Instant::now() >= deadline {
                    return Err(uncertain());
                }
                // SAFETY: a pidfd pins the current process identity without signaling it.
                let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
                if fd < 0 {
                    if io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                        continue;
                    }
                    return Err(uncertain());
                }
                // SAFETY: pidfd_open just transferred ownership of this descriptor.
                pinned.push((pid as u32, unsafe { OwnedFd::from_raw_fd(fd as i32) }));
            }
            if Instant::now() >= deadline {
                return Err(uncertain());
            }
            if !current()? {
                break;
            }
            for (pid, fd) in pinned {
                membership(pid, group)?;
                // SAFETY: only a fresh pinned member of this exact invocation is targeted.
                let sent = unsafe {
                    libc::syscall(
                        libc::SYS_pidfd_send_signal,
                        fd.as_raw_fd(),
                        libc::SIGKILL,
                        std::ptr::null::<libc::siginfo_t>(),
                        0,
                    )
                };
                if sent < 0 && io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH) {
                    return Err(uncertain());
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}
