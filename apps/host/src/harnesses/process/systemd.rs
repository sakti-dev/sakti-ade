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

fn unit_object_path(unit: &str) -> io::Result<String> {
    if unit.is_empty()
        || !unit
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.'))
    {
        return Err(uncertain());
    }
    Ok(format!(
        "/org/freedesktop/systemd1/unit/{}",
        unit.replace('-', "_2d").replace('.', "_2e")
    ))
}

fn bus_string(line: &str) -> io::Result<&str> {
    let value = line
        .strip_prefix("s \"")
        .and_then(|s| s.strip_suffix('"'))
        .ok_or_else(uncertain)?;
    if value.is_empty() || value.contains(['\\', '"']) || value.chars().any(char::is_control) {
        return Err(uncertain());
    }
    Ok(value)
}

fn bus_bool(line: &str) -> io::Result<bool> {
    match line {
        "b true" => Ok(true),
        "b false" => Ok(false),
        _ => Err(uncertain()),
    }
}

fn bus_invocation(line: &str) -> io::Result<String> {
    let mut parts = line
        .strip_prefix("ay ")
        .ok_or_else(uncertain)?
        .split_ascii_whitespace();
    if parts.next() != Some("16") {
        return Err(uncertain());
    }
    let mut out = String::with_capacity(32);
    let mut count = 0usize;
    for part in parts {
        let byte: u8 = part.parse().map_err(|_| uncertain())?;
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
        count += 1;
    }
    if count != 16 || out.bytes().all(|b| b == b'0') {
        return Err(uncertain());
    }
    Ok(out)
}

fn delegated() -> io::Result<String> {
    // Query only the Slice.ControlGroup property via busctl rather than
    // `systemctl show`, which serializes ~180 properties via GetAll and
    // saturates user systemd's single-threaded event loop under concurrency.
    let output = run(
        "busctl",
        &[
            "--timeout=1",
            "get-property",
            "org.freedesktop.systemd1",
            "/org/freedesktop/systemd1/unit/_2d_2eslice",
            "org.freedesktop.systemd1.Slice",
            "ControlGroup",
        ],
    )?;
    let mut lines = output.lines();
    let line = lines.next().ok_or_else(uncertain)?;
    if lines.next().is_some() {
        return Err(uncertain());
    }
    let path = bus_string(line)?;
    cgroup(path)?;
    Ok(path.into())
}

fn show(r: &Receipt, pid: Option<u32>) -> io::Result<Live> {
    let obj = unit_object_path(&r.unit)?;
    let unit_props = run(
        "busctl",
        &[
            "--timeout=1",
            "get-property",
            "org.freedesktop.systemd1",
            &obj,
            "org.freedesktop.systemd1.Unit",
            "Id",
            "LoadState",
            "ActiveState",
            "Transient",
            "InvocationID",
        ],
    )?;
    let unit_lines: Vec<&str> = unit_props.lines().collect();
    if unit_lines.len() != 5 {
        return Err(uncertain());
    }
    let id = bus_string(unit_lines[0])?;
    let load_state = bus_string(unit_lines[1])?;
    let active_state = bus_string(unit_lines[2])?;
    let transient = bus_bool(unit_lines[3])?;
    if id != r.unit
        || !transient
        || load_state != "loaded"
        || (pid.is_some() && active_state != "active")
    {
        return Err(uncertain());
    }
    let invocation = bus_invocation(unit_lines[4])?;

    let scope_props = run(
        "busctl",
        &[
            "--timeout=1",
            "get-property",
            "org.freedesktop.systemd1",
            &obj,
            "org.freedesktop.systemd1.Scope",
            "Slice",
            "ControlGroup",
            "Delegate",
        ],
    )?;
    let scope_lines: Vec<&str> = scope_props.lines().collect();
    if scope_lines.len() != 3 {
        return Err(uncertain());
    }
    let slice = bus_string(scope_lines[0])?;
    let group = bus_string(scope_lines[1])?;
    let delegate = bus_bool(scope_lines[2])?;
    if slice != r.slice() || delegate {
        return Err(uncertain());
    }
    if group != format!("{}/{}/{}", delegated()?, r.slice(), r.unit)
        || r.invocation.as_deref().is_some_and(|v| v != invocation)
        || r.group.as_deref().is_some_and(|v| v != group)
    {
        // A positively observed replacement is not a GC race.
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "scope binding changed",
        ));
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
        invocation,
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
    // Query exact unit state directly from user systemd in O(1).
    let obj = unit_object_path(&r.unit)?;
    let unit_props = run(
        "busctl",
        &[
            "--timeout=1",
            "get-property",
            "org.freedesktop.systemd1",
            &obj,
            "org.freedesktop.systemd1.Unit",
            "Id",
            "LoadState",
            "ActiveState",
            "Transient",
            "InvocationID",
        ],
    )?;
    let unit_lines: Vec<&str> = unit_props.lines().collect();
    if unit_lines.len() != 5 {
        return Err(uncertain());
    }
    if bus_string(unit_lines[0])? != r.unit {
        return Err(uncertain());
    }
    if bus_string(unit_lines[1])? != "not-found"
        || bus_string(unit_lines[2])? != "inactive"
        || bus_bool(unit_lines[3])?
        || unit_lines[4] != "ay 0"
    {
        return Ok(false);
    }
    // Even an unbound gate may already have been migrated. Check the
    // expected kernel path independently of the manager's unit inventory.
    let group = format!("{}/{}/{}", delegated()?, r.slice(), r.unit);
    if r.group.as_ref().is_some_and(|expected| expected != &group) {
        return Err(uncertain());
    }
    let path = PathBuf::from(format!("/sys/fs/cgroup{group}"));
    if path.try_exists()? && populated(&cgroup(&group)?)? {
        return Err(uncertain());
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
                "4",
                "Delegate",
                "b",
                "false",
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
            Err(e) if pid.is_none() && e.kind() != io::ErrorKind::InvalidData => {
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

    fn kill(&self, _: &Receipt) -> io::Result<()> {
        // Never perform an unchecked transition on a production scope.
        Err(uncertain())
    }

    fn kill_checked(&self, r: &Receipt, check: &dyn Fn() -> io::Result<()>) -> io::Result<()> {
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
                check()?;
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
            for (pid, fd) in pinned {
                // No cached authorization across member signals. The pidfd
                // pins identity even if a member exits while we revalidate.
                if !current()? {
                    return Ok(());
                }
                if Instant::now() >= deadline {
                    return Err(uncertain());
                }
                check()?;
                match membership(pid, group) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    result => result?,
                }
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
