//! Bounded local Git invocations. No shell, hooks, filters, submodule recursion or credentials.
use sakti_protocol::BuildPreparationError as E;
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsStr,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    process::Command,
    sync::watch,
};
pub(crate) type G<T> = Result<T, E>;
pub(crate) type Stop = watch::Receiver<bool>;
const LIMIT: usize = 128 * 1024;
pub(crate) async fn stopped(mut stop: Stop) {
    if *stop.borrow() {
        return;
    }
    let _ = stop.wait_for(|v| *v).await;
}
struct Group(i32);
impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: child owns an isolated process group; never signal the host process group.
        unsafe {
            libc::kill(-self.0, libc::SIGKILL);
        }
    }
}
async fn capped(mut pipe: impl AsyncRead + Unpin) -> G<Vec<u8>> {
    let mut v = Vec::new();
    (&mut pipe)
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut v)
        .await
        .map_err(|_| E::GitFailed)?;
    if v.len() > LIMIT {
        return Err(E::GitFailed);
    }
    Ok(v)
}
async fn process(root: &Path, args: &[&OsStr], stop: &Stop) -> G<(i32, Vec<u8>)> {
    process_timed(root, args, stop, OsStr::new("git"), Duration::from_secs(25)).await
}
async fn process_timed(
    root: &Path,
    args: &[&OsStr],
    stop: &Stop,
    program: &OsStr,
    deadline: Duration,
) -> G<(i32, Vec<u8>)> {
    configured_process(root, args, stop, program, deadline, None, None).await
}
async fn configured_process(
    root: &Path,
    args: &[&OsStr],
    stop: &Stop,
    program: &OsStr,
    deadline: Duration,
    index: Option<&Path>,
    input: Option<&[u8]>,
) -> G<(i32, Vec<u8>)> {
    if *stop.borrow() {
        return Err(E::HostInterrupted);
    }
    let mut c = Command::new(program);
    c.current_dir(root)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ATTR_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
            "-c",
            "gc.auto=0",
            "-c",
            "maintenance.auto=false",
            "-c",
            "submodule.recurse=false",
            "-c",
            "core.untrackedCache=false",
            "-c",
            "core.attributesFile=/dev/null",
            "-c",
            "core.excludesFile=/dev/null",
            "-c",
            "core.splitIndex=false",
        ])
        .args(args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .process_group(0);
    if let Some(index) = index {
        c.env("GIT_INDEX_FILE", index)
            .env("GIT_AUTHOR_NAME", "Sakti")
            .env("GIT_COMMITTER_NAME", "Sakti")
            .env("GIT_AUTHOR_EMAIL", "sakti@localhost")
            .env("GIT_COMMITTER_EMAIL", "sakti@localhost")
            .env("GIT_AUTHOR_DATE", "@1000000000 +0000")
            .env("GIT_COMMITTER_DATE", "@1000000000 +0000");
    }
    let mut child = c.spawn().map_err(|_| E::GitFailed)?;
    let group = Group(i32::try_from(child.id().ok_or(E::GitFailed)?).map_err(|_| E::GitFailed)?);
    let pipe = child.stdout.take().ok_or(E::GitFailed)?;
    let result = tokio::select! {
        biased;
        () = stopped(stop.clone()) => Err(E::HostInterrupted),
        _ = tokio::time::sleep(deadline) => Err(E::GitFailed),
        out = async {
            // A bounded, fully written object payload. Nothing is read until stdin closes.
            if let Some(bytes) = input {
                let mut feed = child.stdin.take().ok_or(E::GitFailed)?;
                feed.write_all(bytes).await.map_err(|_| E::GitFailed)?;
                feed.shutdown().await.map_err(|_| E::GitFailed)?;
            }
            tokio::try_join!(capped(pipe), async { child.wait().await.map_err(|_|E::GitFailed) })
        } => out.map(|(out, status)|(status.code().unwrap_or(-1), out)),
    };
    let pgid = group.0;
    drop(group);
    let _ = child.wait().await;
    // If the Host runs as the container reaper/subreaper, orphaned helpers can be our
    // children. Only collect this command's process group; leave other services alone.
    for _ in 0..40 {
        let mut status = 0;
        // SAFETY: pgid is positive and isolated; status points to initialized writable memory.
        let reaped = unsafe { libc::waitpid(-pgid, &mut status, libc::WNOHANG) };
        if reaped > 0 {
            continue;
        }
        if reaped < 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    result
}
pub(crate) async fn run(root: &Path, args: &[&str], stop: &Stop) -> G<Vec<u8>> {
    let args = args.iter().map(OsStr::new).collect::<Vec<_>>();
    let (code, out) = process(root, &args, stop).await?;
    if code != 0 {
        return Err(E::GitFailed);
    }
    Ok(out)
}
pub(crate) async fn indexed(root: &Path, args: &[&str], stop: &Stop, index: &Path) -> G<Vec<u8>> {
    indexed_stdin(root, args, stop, index, None).await
}

/// Alternate-index invocation with an optional bounded object payload on stdin.
pub(crate) async fn indexed_stdin(
    root: &Path,
    args: &[&str],
    stop: &Stop,
    index: &Path,
    input: Option<&[u8]>,
) -> G<Vec<u8>> {
    let argv = args.iter().map(OsStr::new).collect::<Vec<_>>();
    let (code, bytes) = configured_process(
        root,
        &argv,
        stop,
        OsStr::new("git"),
        Duration::from_secs(25),
        Some(index),
        input,
    )
    .await?;
    if code == 0 {
        Ok(bytes)
    } else {
        Err(E::GitFailed)
    }
}

pub(crate) async fn missing_ref(root: &Path, branch: &str, stop: &Stop) -> G<bool> {
    let args = ["show-ref", "--verify", "--quiet", branch];
    let a = args.iter().map(OsStr::new).collect::<Vec<_>>();
    match process(root, &a, stop).await?.0 {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(E::GitFailed),
    }
}
pub(crate) async fn text(root: &Path, args: &[&str], stop: &Stop) -> G<String> {
    let mut bytes = run(root, args, stop).await?;
    if bytes.pop() != Some(b'\n') || bytes.contains(&b'\n') || bytes.contains(&0) {
        return Err(E::GitFailed);
    }
    String::from_utf8(bytes).map_err(|_| E::GitFailed)
}
pub(crate) fn stamp(p: &Path) -> G<String> {
    let meta = fs::symlink_metadata(p).map_err(|_| E::ProjectUnavailable)?;
    if !meta.is_dir() {
        return Err(E::ProjectUnavailable);
    }
    Ok(format!("{}:{}", meta.dev(), meta.ino()))
}
pub(crate) fn exact(p: &Path) -> G<&Path> {
    if !p.is_absolute() || p.canonicalize().map_err(|_| E::ProjectUnavailable)? != p {
        return Err(E::ProjectUnavailable);
    }
    Ok(p)
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Location {
    pub root: PathBuf,
    pub common: PathBuf,
    root_id: String,
    common_id: String,
}
pub(crate) async fn location(root: PathBuf, stop: &Stop) -> G<Location> {
    exact(&root)?;
    let top = text(&root, &["rev-parse", "--show-toplevel"], stop).await?;
    if root != Path::new(&top) {
        return Err(E::ProjectUnavailable);
    }
    let common = PathBuf::from(
        text(
            &root,
            &["rev-parse", "--path-format=absolute", "--git-common-dir"],
            stop,
        )
        .await?,
    );
    exact(&common)?;
    Ok(Location {
        root_id: stamp(&root)?,
        common_id: stamp(&common)?,
        root,
        common,
    })
}
pub(crate) fn oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub(crate) fn branch(s: &str) -> bool {
    s.len() <= 255
        && s.starts_with("refs/heads/")
        && !s.ends_with('.')
        && !s.contains("..")
        && !s.contains("@{")
        && s.split('/')
            .all(|p| !p.is_empty() && !p.starts_with('.') && !p.ends_with(".lock"))
        && s.bytes()
            .all(|b| b > 32 && b != 127 && !b"~^:?*[\\".contains(&b))
}
pub(crate) async fn tip(root: &Path, branch: &str, stop: &Stop) -> G<String> {
    if !self::branch(branch) {
        return Err(E::BaseChanged);
    }
    let oid = text(
        root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{branch}^{{commit}}"),
        ],
        stop,
    )
    .await?;
    if !self::oid(&oid) {
        return Err(E::BaseChanged);
    }
    Ok(oid)
}
pub(crate) async fn no_filters(root: &Path, stop: &Stop) -> G<()> {
    // Some repositories configure a smudge/process driver that checkout or status would execute.
    // Decline these rather than evaluating repository configuration as a command.
    let a = [
        "config",
        "--name-only",
        "--get-regexp",
        "^(filter\\.|core\\.alternaterefscommand$|extensions\\.partialclone$|remote\\..*\\.promisor$)",
    ];
    let a = a.iter().map(OsStr::new).collect::<Vec<_>>();
    match process(root, &a, stop).await?.0 {
        1 => Ok(()),
        _ => Err(E::GitFailed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[tokio::test]
    async fn timeout_cancel_and_missing_program_are_bounded() {
        let root = std::env::temp_dir().join(format!("build-git-peer-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let script = root.join("peer");
        // Local controlled Git peer only. A grandchild inherits the stdout pipe after the parent exits.
        fs::write(
            &script,
            "#!/bin/sh\nsleep 40 &\necho $! > child.pid\nexit 0\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        for cancel in [false, true] {
            let (tx, stop) = watch::channel(false);
            let kill = async {
                if cancel {
                    tokio::time::timeout(Duration::from_secs(5), async {
                        while !fs::read_to_string(root.join("child.pid"))
                            .is_ok_and(|pid| !pid.trim().is_empty())
                        {
                            tokio::time::sleep(Duration::from_millis(5)).await
                        }
                    })
                    .await
                    .unwrap();
                    tx.send(true).unwrap();
                }
            };
            let (out, ()) = tokio::join!(
                process_timed(
                    &root,
                    &[],
                    &stop,
                    script.as_os_str(),
                    Duration::from_secs(if cancel { 10 } else { 4 })
                ),
                kill
            );
            assert_eq!(
                out.unwrap_err(),
                if cancel {
                    E::HostInterrupted
                } else {
                    E::GitFailed
                }
            );
            let id = fs::read_to_string(root.join("child.pid")).unwrap();
            let proc = PathBuf::from(format!("/proc/{}/stat", id.trim()));
            tokio::time::timeout(Duration::from_secs(2), async {
                while fs::read_to_string(&proc).is_ok_and(|s| !s.contains(") Z ")) {
                    tokio::time::sleep(Duration::from_millis(5)).await
                }
            })
            .await
            .unwrap();
            fs::remove_file(root.join("child.pid")).unwrap();
        }
        let (_tx, stop) = watch::channel(false);
        assert_eq!(
            process_timed(
                &root,
                &[],
                &stop,
                root.join("missing").as_os_str(),
                Duration::from_secs(1)
            )
            .await
            .unwrap_err(),
            E::GitFailed
        );
        fs::remove_dir_all(root).unwrap();
    }
}
