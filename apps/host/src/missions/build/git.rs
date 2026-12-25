//! Bounded local Git invocations. No shell, hooks, filters, submodule recursion or credentials.
use sakti_protocol::BuildPreparationError as E;
use serde::{Deserialize, Serialize};
use std::{
    ffi::{CString, OsStr},
    fs::{self, File},
    io::Read,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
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

/// Reject configured merge and diff drivers before any tree combination or
/// merge-tree: a configured driver can execute project commands. Scans local
/// (and per-worktree) configuration without the safe command-line overrides.
/// Verify and Merge share this exact check.
pub(crate) async fn no_merge_drivers(root: &Path, stop: &Stop) -> G<()> {
    let mut config = run(
        root,
        &[
            "config",
            "--local",
            "--includes",
            "--name-only",
            "--list",
            "-z",
        ],
        stop,
    )
    .await?;
    if config
        .split(|byte| *byte == 0)
        .any(|name| name.eq_ignore_ascii_case(b"extensions.worktreeconfig"))
        && text(
            root,
            &[
                "config",
                "--local",
                "--includes",
                "--bool",
                "--get",
                "extensions.worktreeConfig",
            ],
            stop,
        )
        .await?
            == "true"
    {
        config.extend(
            run(
                root,
                &[
                    "config",
                    "--worktree",
                    "--includes",
                    "--name-only",
                    "--list",
                    "-z",
                ],
                stop,
            )
            .await?,
        );
    }
    for key in config.split(|b| *b == 0) {
        let key = String::from_utf8_lossy(key).to_ascii_lowercase();
        if key.starts_with("merge.")
            || key.starts_with("diff.")
            || key.starts_with("submodule.")
            || matches!(
                key.as_str(),
                "core.sparsecheckout"
                    | "core.worktree"
                    | "core.ignorestat"
                    | "core.fsmonitorhookversion"
                    | "core.alternaterefscommand"
            )
        {
            return Err(E::GitFailed);
        }
    }
    Ok(())
}

/// The delivered content of one reviewed merge, without touching refs, the
/// index or any worktree. `Ready` names the exact commit Merge must deliver;
/// `Conflict` carries the real conflict tree and paths for repair evidence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Combined {
    Ready(String),
    Conflict { tree: String, paths: Vec<String> },
}

/// True when `a` is an ancestor of `b` in the object graph.
async fn ancestor_of(root: &Path, a: &str, b: &str, stop: &Stop) -> G<bool> {
    let args = ["merge-base", "--is-ancestor", a, b];
    let args = args.iter().map(OsStr::new).collect::<Vec<_>>();
    match process(root, &args, stop).await?.0 {
        0 => Ok(true),
        1 => Ok(false),
        _ => Err(E::GitFailed),
    }
}

/// Combine two pinned commits with indexless merge-tree. Exit 1 with conflict
/// names is meaningful evidence, not a Git failure. Output stays under the
/// shared 128 KiB capture cap.
async fn combine_tree(
    root: &Path,
    target: &str,
    mission: &str,
    stop: &Stop,
) -> G<(String, Option<Vec<String>>)> {
    let args = [
        "merge-tree",
        "--write-tree",
        "--name-only",
        "--no-messages",
        "-z",
        target,
        mission,
    ];
    let args = args.iter().map(OsStr::new).collect::<Vec<_>>();
    let (code, out) = process(root, &args, stop).await?;
    if out.last() != Some(&0) {
        return Err(E::GitFailed);
    }
    let raw = String::from_utf8(out[..out.len() - 1].to_vec()).map_err(|_| E::GitFailed)?;
    let mut parts = raw.split('\0');
    let tree = parts
        .next()
        .filter(|s| oid(s))
        .ok_or(E::GitFailed)?
        .to_owned();
    let paths: Vec<String> = parts.map(str::to_owned).collect();
    match code {
        0 if paths.is_empty() => Ok((tree, None)),
        1 if !paths.is_empty() && paths.iter().all(|p| !p.is_empty()) => Ok((tree, Some(paths))),
        _ => Err(E::GitFailed),
    }
}

/// Build the deterministic merge candidate commit from raw bytes. Every byte
/// is fixed by the Host: no ambient identity, clock, configuration or filter
/// can alter the OID, so Verify can persist it and Merge must recompute
/// exactly this commit. hash-object validates nothing and executes nothing;
/// `-w` stores the object so the pinned evidence readers can resolve it.
async fn pin_commit(
    root: &Path,
    tree: &str,
    target: &str,
    mission: &str,
    stop: &Stop,
) -> G<String> {
    let raw = format!(
        "tree {tree}\nparent {target}\nparent {mission}\n\
         author Sakti <mission@localhost> 1000000000 +0000\n\
         committer Sakti <mission@localhost> 1000000000 +0000\n\
         \nMerge approved Mission result\n"
    );
    let args = ["hash-object", "-t", "commit", "-w", "--stdin"];
    let args = args.iter().map(OsStr::new).collect::<Vec<_>>();
    let (code, mut out) = configured_process(
        root,
        &args,
        stop,
        OsStr::new("git"),
        Duration::from_secs(25),
        None,
        Some(raw.as_bytes()),
    )
    .await?;
    if code != 0 || out.len() > 65 || out.pop() != Some(b'\n') {
        return Err(E::GitFailed);
    }
    let id = String::from_utf8(out).map_err(|_| E::GitFailed)?;
    if !self::oid(&id) {
        return Err(E::GitFailed);
    }
    Ok(id)
}

/// Combine the pinned target and Mission commits into the exact commit Merge
/// would deliver. A fast-forward in either direction needs no tree
/// combination: when the target already contains the Mission work the
/// delivered content is the target tip, and when the Mission contains the
/// target the plain Mission commit is kept. A diverged pair is combined with
/// merge-tree into a deterministic commit after rejecting configured merge
/// and diff drivers. No ref, index or worktree is ever mutated.
pub(crate) async fn combined_commit(
    root: &Path,
    target: &str,
    mission: &str,
    stop: &Stop,
) -> G<Combined> {
    if !oid(target) || !oid(mission) {
        return Err(E::GitFailed);
    }
    if ancestor_of(root, target, mission, stop).await? {
        // The target is an ancestor of the Mission commit: the merge is a
        // plain fast-forward to the reviewed Mission work.
        return Ok(Combined::Ready(mission.to_owned()));
    }
    if ancestor_of(root, mission, target, stop).await? {
        // The target already contains the Mission work: merging is a no-op
        // and the delivered content is the target tip.
        return Ok(Combined::Ready(target.to_owned()));
    }
    no_merge_drivers(root, stop).await?;
    let (tree, conflict) = combine_tree(root, target, mission, stop).await?;
    match conflict {
        Some(paths) => Ok(Combined::Conflict { tree, paths }),
        None => Ok(Combined::Ready(
            pin_commit(root, &tree, target, mission, stop).await?,
        )),
    }
}

pub(crate) const CHECK_REQUIRED: &str = "contract_freeze_check_required";
pub(crate) const CHECK_UNAVAILABLE: &str = "contract_freeze_check_unavailable";
pub(crate) const CHECK_SNAPSHOT_MISSING: &str = "contract_freeze_check_snapshot_missing";
pub(crate) const CHECK_SNAPSHOT_STALE: &str = "contract_freeze_check_snapshot_stale";
pub(crate) const SINGLE_PROJECT_REQUIRED: &str = "contract_freeze_single_project_required";

// As in the CodeDB projection, resolve beneath a pinned directory in a single
// kernel walk. Pin with O_PATH first: even a device or FIFO is never read-opened.
pub(crate) fn worktree_text(root: &File, path: &str) -> Result<String, &'static str> {
    #[repr(C)]
    struct How {
        flags: u64,
        mode: u64,
        resolve: u64,
    }
    let name = CString::new(path).map_err(|_| CHECK_UNAVAILABLE)?;
    let how = How {
        flags: (libc::O_PATH | libc::O_CLOEXEC) as u64,
        mode: 0,
        // RESOLVE_BENEATH | NO_SYMLINKS | NO_MAGICLINKS | NO_XDEV
        resolve: 0x08 | 0x04 | 0x02 | 0x01,
    };
    // SAFETY: live directory fd, NUL-terminated path, open_how v0 layout.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            root.as_raw_fd(),
            name.as_ptr(),
            &raw const how,
            size_of::<How>(),
        )
    };
    if fd < 0 {
        return Err(CHECK_UNAVAILABLE);
    }
    // SAFETY: openat2 returned a new descriptor, transferred exactly once.
    let pin = unsafe { File::from_raw_fd(fd as i32) };
    let before = pin.metadata().map_err(|_| CHECK_UNAVAILABLE)?;
    if !before.is_file() || before.nlink() != 1 || before.mode() & 0o444 == 0 {
        return Err(CHECK_UNAVAILABLE);
    }
    if before.len() > 16 * 1024 {
        return Err("request_too_large");
    }
    let mut bytes = Vec::new();
    File::open(format!("/proc/self/fd/{}", pin.as_raw_fd()))
        .map_err(|_| CHECK_UNAVAILABLE)?
        .take(before.len() + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| CHECK_UNAVAILABLE)?;
    let after = pin.metadata().map_err(|_| CHECK_UNAVAILABLE)?;
    if bytes.len() as u64 != before.len()
        || before.len() != after.len()
        || before.ctime() != after.ctime()
        || before.ctime_nsec() != after.ctime_nsec()
    {
        return Err(CHECK_UNAVAILABLE);
    }
    String::from_utf8(bytes).map_err(|_| CHECK_UNAVAILABLE)
}

pub(crate) fn check_digest(content: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(content))
}

pub(crate) fn valid_check_text(text: &str) -> bool {
    text.len() <= 16 * 1024
        && !text.trim().is_empty()
        && !text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

pub(crate) fn confirm_worktree_check(
    root: &Path,
    directory: &str,
    check: &sakti_protocol::VerificationCheck,
    digest: &str,
) -> Result<(), &'static str> {
    let pin = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(root)
        .map_err(|_| CHECK_SNAPSHOT_STALE)?;
    let metadata = pin.metadata().map_err(|_| CHECK_SNAPSHOT_STALE)?;
    if format!("{}:{}", metadata.dev(), metadata.ino()) != directory || !check.is_valid() {
        return Err(CHECK_SNAPSHOT_STALE);
    }
    let text = worktree_text(&pin, &check.script).map_err(|_| CHECK_SNAPSHOT_STALE)?;
    if check_digest(text.as_bytes()) != digest || stamp(root).ok().as_deref() != Some(directory) {
        return Err(CHECK_SNAPSHOT_STALE);
    }
    Ok(())
}

pub(crate) async fn reviewed_check_snapshot(
    db: &mut reylo::sqlx::SqliteConnection,
    mission: &str,
    revision: u32,
    project: &str,
    check: &sakti_protocol::VerificationCheck,
) -> Result<sakti_protocol::VerificationCheckSnapshot, &'static str> {
    if !check.is_valid() {
        return Err(CHECK_UNAVAILABLE);
    }
    let (sha256, content): (String, Vec<u8>) = reylo::sqlx::query_as(
        "SELECT sha256,content FROM specify_verification_check_snapshots
         WHERE mission_id=? AND revision=? AND project_id=? AND path=?",
    )
    .bind(mission)
    .bind(revision)
    .bind(project)
    .bind(&check.script)
    .fetch_optional(db)
    .await
    .map_err(|_| "store_unavailable")?
    .ok_or(CHECK_SNAPSHOT_MISSING)?;
    if content.is_empty() || content.len() > 16 * 1024 || check_digest(&content) != sha256 {
        return Err(CHECK_UNAVAILABLE);
    }
    let text = String::from_utf8(content).map_err(|_| CHECK_UNAVAILABLE)?;
    if !valid_check_text(&text) {
        return Err(CHECK_UNAVAILABLE);
    }
    Ok(sakti_protocol::VerificationCheckSnapshot {
        project_id: project.to_owned(),
        path: check.script.clone(),
        sha256,
        text,
    })
}

pub(crate) async fn approved_check_snapshot(
    db: &mut reylo::sqlx::SqliteConnection,
    build: &str,
    project: &str,
    specification: &sakti_protocol::SpecificationRevision,
) -> Result<Option<sakti_protocol::VerificationCheckSnapshot>, &'static str> {
    let Some(check) = specification
        .content
        .verification_check
        .as_ref()
        .filter(|check| !check.source.is_pinned_base())
    else {
        return Ok(None);
    };
    let digest: Option<String> = reylo::sqlx::query_scalar(
        "SELECT b.verification_check_sha256 FROM build_authorizations b
         JOIN build_members m USING(build_id)
         WHERE build_id=? AND b.mission_id=? AND b.revision=? AND m.project_id=?",
    )
    .bind(build)
    .bind(&specification.mission_id)
    .bind(specification.revision)
    .bind(project)
    .fetch_one(&mut *db)
    .await
    .map_err(|_| CHECK_UNAVAILABLE)?;
    let snapshot = reviewed_check_snapshot(
        db,
        &specification.mission_id,
        specification.revision,
        project,
        check,
    )
    .await?;
    if digest.as_deref() != Some(&snapshot.sha256) {
        return Err(CHECK_UNAVAILABLE);
    }
    Ok(Some(snapshot))
}

pub(crate) async fn contract_freeze_readiness(
    content: &sakti_protocol::SpecificationContent,
    projects: &[sakti_protocol::ProposalProject],
    location: Option<&Location>,
    stop: &Stop,
) -> Result<(), &'static str> {
    let [project] = projects else {
        return Err(SINGLE_PROJECT_REQUIRED);
    };
    let check = content.verification_check.as_ref().ok_or(CHECK_REQUIRED)?;
    if !check.source.is_pinned_base() {
        return Err(CHECK_SNAPSHOT_MISSING);
    }
    let location = location.ok_or(CHECK_UNAVAILABLE)?;
    if !check.is_valid() || !oid(&project.base_commit) {
        return Err(CHECK_UNAVAILABLE);
    }
    pinned_text_blob(&location.common, &project.base_commit, &check.script, stop)
        .await
        .map_err(|_| CHECK_UNAVAILABLE)?;
    Ok(())
}

pub(crate) async fn pinned_text_blob(
    dir: &Path,
    commit: &str,
    path: &str,
    stop: &watch::Receiver<bool>,
) -> Result<String, &'static str> {
    // Read a literal path from a pinned Git object store. The shared runner disables
    // replacements, external protocols, hooks, filters and lazy fetching.
    const FILE_UNAVAILABLE: &str = "review_file_unavailable";
    const FILE_INVALID: &str = "review_file_invalid_text";
    const FILE_LIMIT: usize = 16 * 1024;
    let kind = text(
        dir,
        &["--git-dir=.", "--no-lazy-fetch", "cat-file", "-t", commit],
        stop,
    )
    .await
    .map_err(|_| FILE_UNAVAILABLE)?;
    if kind != "commit" {
        return Err(FILE_UNAVAILABLE);
    }
    let entry = run(
        dir,
        &[
            "--git-dir=.",
            "--no-lazy-fetch",
            "--literal-pathspecs",
            "ls-tree",
            "--full-tree",
            "-z",
            "-l",
            commit,
            "--",
            path,
        ],
        stop,
    )
    .await
    .map_err(|_| FILE_UNAVAILABLE)?;
    let (header, found) = std::str::from_utf8(&entry)
        .ok()
        .and_then(|record| record.strip_suffix('\0'))
        .and_then(|record| record.split_once('\t'))
        .ok_or(FILE_UNAVAILABLE)?;
    let mut fields = header.split_ascii_whitespace();
    if found != path
        || !matches!(fields.next(), Some("100644" | "100755"))
        || fields.next() != Some("blob")
    {
        return Err("review_file_not_regular");
    }
    let oid = fields.next().ok_or(FILE_UNAVAILABLE)?;
    let size = fields
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .ok_or(FILE_UNAVAILABLE)?;
    if fields.next().is_some() || oid.len() != commit.len() || !self::oid(oid) {
        return Err(FILE_UNAVAILABLE);
    }
    if size > FILE_LIMIT {
        return Err("review_file_too_large");
    }
    // ls-tree infers the kind from the mode. Reject malformed entries that
    // would let cat-file peel a tag rather than return the exact object.
    if text(
        dir,
        &["--git-dir=.", "--no-lazy-fetch", "cat-file", "-t", oid],
        stop,
    )
    .await
    .map_err(|_| FILE_UNAVAILABLE)?
        != "blob"
    {
        return Err("review_file_not_regular");
    }
    let bytes = run(
        dir,
        &["--git-dir=.", "--no-lazy-fetch", "cat-file", "blob", oid],
        stop,
    )
    .await
    .map_err(|_| FILE_UNAVAILABLE)?;
    if bytes.len() != size {
        return Err(FILE_UNAVAILABLE);
    }
    let text = String::from_utf8(bytes).map_err(|_| FILE_INVALID)?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(FILE_INVALID);
    }
    Ok(text)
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

    async fn commit_file(root: &Path, name: &str, body: &str, message: &str) -> String {
        let (_keep, stop) = watch::channel(false);
        fs::write(root.join(name), body).unwrap();
        run(root, &["add", name], &stop).await.unwrap();
        // The fixture identity is fixed here; combined_commit never reads it.
        let _ = run(
            root,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@localhost",
                "commit",
                "-qm",
                message,
            ],
            &stop,
        )
        .await;
        text(root, &["rev-parse", "HEAD"], &stop).await.unwrap()
    }

    #[tokio::test]
    async fn combined_candidate_is_deterministic_and_leaves_refs_alone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("r");
        fs::create_dir(&root).unwrap();
        let (_keep, stop) = watch::channel(false);
        run(&root, &["init", "-q", "-b", "main"], &stop)
            .await
            .unwrap();
        let base = commit_file(&root, "data.json", "{\"a\":0}\n", "base").await;
        // Diverge: one target commit and one Mission commit editing the same file.
        run(&root, &["checkout", "-q", "-b", "mission", &base], &stop)
            .await
            .unwrap();
        let mission = commit_file(&root, "data.json", "{\"a\": 1}\n", "mission").await;
        run(&root, &["checkout", "-q", "main"], &stop)
            .await
            .unwrap();
        fs::write(root.join("independent"), "target\n").unwrap();
        run(&root, &["add", "independent"], &stop).await.unwrap();
        let _ = run(
            &root,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@localhost",
                "commit",
                "-qm",
                "target side",
            ],
            &stop,
        )
        .await;
        let target = text(&root, &["rev-parse", "HEAD"], &stop).await.unwrap();

        let first = combined_commit(&root, &target, &mission, &stop)
            .await
            .unwrap();
        let Combined::Ready(candidate) = &first else {
            panic!("expected a clean combination");
        };
        // Recomputation is byte-exact: same OID, independent of clock or identity.
        let second = combined_commit(&root, &target, &mission, &stop)
            .await
            .unwrap();
        assert_eq!(first, second);
        // Both parents pinned, combined tree equals the target tree for the
        // untouched file and the Mission tree for the merged file.
        let parents = text(&root, &["rev-list", "--parents", "-1", candidate], &stop)
            .await
            .unwrap();
        assert_eq!(parents, format!("{candidate} {target} {mission}"));
        let show = |commit: &str, file: &str| {
            let root = root.clone();
            let file = file.to_owned();
            let commit = commit.to_owned();
            async move {
                let (_keep, stop) = watch::channel(false);
                String::from_utf8(
                    run(&root, &["show", &format!("{commit}:{file}")], &stop)
                        .await
                        .unwrap(),
                )
                .unwrap()
            }
        };
        assert_eq!(show(candidate, "data.json").await, "{\"a\": 1}\n");
        assert_eq!(show(candidate, "independent").await, "target\n");
        // Only the new object was written; neither branch ref moved.
        assert_eq!(
            text(&root, &["rev-parse", "main"], &stop).await.unwrap(),
            target
        );
        assert_eq!(
            text(&root, &["rev-parse", "mission"], &stop).await.unwrap(),
            mission
        );
    }

    #[tokio::test]
    async fn combined_fast_forward_and_conflict_are_reported_without_writes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("r");
        fs::create_dir(&root).unwrap();
        let (_keep, stop) = watch::channel(false);
        run(&root, &["init", "-q", "-b", "main"], &stop)
            .await
            .unwrap();
        let base = commit_file(&root, "data.json", "{\"a\":0}\n", "base").await;
        // Fast-forward: the Mission commit contains the target.
        run(&root, &["checkout", "-q", "-b", "mission", &base], &stop)
            .await
            .unwrap();
        let mission = commit_file(&root, "data.json", "{\"a\": 1}\n", "ff").await;
        assert_eq!(
            combined_commit(&root, &base, &mission, &stop)
                .await
                .unwrap(),
            Combined::Ready(mission.clone())
        );
        // Reverse fast-forward: the target contains the Mission work, so the
        // delivered content is the target tip.
        assert_eq!(
            combined_commit(&root, &mission, &base, &stop)
                .await
                .unwrap(),
            Combined::Ready(mission.clone())
        );
        // Conflict: both sides change the same line differently.
        run(&root, &["checkout", "-q", "main"], &stop)
            .await
            .unwrap();
        let _ = commit_file(&root, "data.json", "{\"a\":2}\n", "clash").await;
        let target = text(&root, &["rev-parse", "HEAD"], &stop).await.unwrap();
        match combined_commit(&root, &target, &mission, &stop)
            .await
            .unwrap()
        {
            Combined::Conflict { paths, .. } => assert_eq!(paths, ["data.json"]),
            other => panic!("expected a conflict, got {other:?}"),
        }
        assert_eq!(
            text(&root, &["rev-parse", "main"], &stop).await.unwrap(),
            target
        );
    }
}
