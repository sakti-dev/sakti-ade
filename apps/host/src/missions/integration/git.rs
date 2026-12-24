//! All Git commands use the Build runner (empty environment, no hooks/network,
//! capped output, timeout, process-group cancellation and explicit reaping).
use super::{
    Service,
    store::{self, Evidence, Job, Member, Plan, Retry},
};
use crate::builds::{
    directory::Dir,
    git::{self, G, Location, Stop, run, text},
    prepare::{registration, verify, verify_identity},
};
use sakti_protocol::{BuildPreparationError as E, BuildWorktree, WorktreePreparationStatus};
use std::{
    fs::OpenOptions,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

pub(super) enum Failure {
    Changed,
    Conflict(String),
}

impl From<E> for Failure {
    fn from(_: E) -> Self {
        Self::Changed
    }
}

fn ensure(ok: bool) -> G<()> {
    if ok { Ok(()) } else { Err(E::WorktreeChanged) }
}

fn read_file(path: &Path) -> G<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| E::WorktreeChanged)?;
    let meta = file.metadata().map_err(|_| E::WorktreeChanged)?;
    ensure(meta.is_file() && meta.nlink() == 1 && meta.len() <= 65536)?;
    let mut data = Vec::new();
    file.take(65537)
        .read_to_end(&mut data)
        .map_err(|_| E::WorktreeChanged)?;
    ensure(data.len() <= 65536)?;
    Ok(data)
}

async fn safe_config(path: &Path, stop: &Stop) -> G<()> {
    git::no_filters(path, stop).await?;
    let config = run(path, &["config", "-z", "--name-only", "--list"], stop).await?;
    for raw in config.split(|b| *b == 0) {
        let name = raw.to_ascii_lowercase();
        ensure(
            !(name.starts_with(b"merge.") && name.ends_with(b".driver"))
                && !name.ends_with(b".mergeoptions")
                && !matches!(
                    name.as_slice(),
                    b"merge.default"
                        | b"core.sparsecheckout"
                        | b"core.worktree"
                        | b"extensions.worktreeconfig"
                ),
        )?;
    }
    Ok(())
}

async fn guard_index(tree: &Path, stop: &Stop) -> G<()> {
    // status alone can hide assume-unchanged / skip-worktree edits.
    let files = run(tree, &["ls-files", "-v", "-z"], stop).await?;
    ensure(
        files
            .split(|b| *b == 0)
            .all(|p| p.is_empty() || p.starts_with(b"H ")),
    )?;
    let admin = PathBuf::from(text(tree, &["rev-parse", "--absolute-git-dir"], stop).await?);
    for name in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "REBASE_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "index.lock",
    ] {
        ensure(
            admin
                .join(name)
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
        )?;
    }
    Ok(())
}

async fn ancestor(root: &Path, before: &str, after: &str, stop: &Stop) -> G<()> {
    ensure(git::oid(before) && git::oid(after) && before.len() == after.len())?;
    run(root, &["merge-base", "--is-ancestor", before, after], stop).await?;
    Ok(())
}

fn member_tree(member: &Member, tip: &str) -> BuildWorktree {
    BuildWorktree {
        project_id: member.id.clone(),
        base_branch: member.base_branch.clone(),
        base_commit: tip.into(),
        branch: member.branch.clone(),
        path: Some(member.path.clone()),
        status: WorktreePreparationStatus::Ready,
        error_code: None,
    }
}

struct Observed {
    loc: Location,
    tip: String,
}

async fn inspect(root: &Path, e: &Evidence, stop: &Stop) -> G<Observed> {
    let m = e.member().ok_or(E::WorktreeChanged)?;
    let mid = &e.build.key.mission_id;
    let a = &e.completed;
    let id = &a.key.attempt_id;
    let mission = root.join("missions").join(mid);
    let tree = mission.join("worktrees").join(&m.id);
    let worker = if e.direct {
        tree.clone()
    } else {
        mission.join("workers").join(id)
    };
    let loc: Location = serde_json::from_str(&m.location).map_err(|_| E::ProjectUnavailable)?;
    ensure(
        Path::new(&m.path) == tree
            && Path::new(&e.path) == worker
            && (if e.direct {
                e.branch == m.branch && e.directory == m.directory
            } else {
                e.branch == format!("sakti/w/{mid}/{id}")
            })
            && git::oid(&a.result_commit)
            && git::oid(&a.base_commit)
            && git::location(loc.root.clone(), stop).await? == loc,
    )?;
    for path in [&tree, &worker] {
        ensure(
            !path.starts_with(&loc.root)
                && !path.starts_with(&loc.common)
                && !loc.root.starts_with(path)
                && !loc.common.starts_with(path),
        )?;
    }
    ensure(
        loc.common
            .join("info/grafts")
            .symlink_metadata()
            .is_err_and(|x| x.kind() == std::io::ErrorKind::NotFound),
    )?;
    safe_config(&loc.root, stop).await?;
    let reference = format!("refs/heads/{}", m.branch);
    let tip = git::tip(&loc.root, &reference, stop).await?;
    ensure(!e.direct || tip == a.result_commit)?;
    let target = member_tree(m, &tip);
    let mut source = member_tree(m, &a.result_commit);
    source.branch.clone_from(&e.branch);
    source.path = Some(e.path.clone());
    verify(&loc, &tree, &target, &m.directory, stop).await?;
    verify(&loc, &worker, &source, &e.directory, stop).await?;
    for (path, branch, head) in [
        (&tree, &m.branch, &tip),
        (&worker, &e.branch, &a.result_commit),
    ] {
        guard_index(path, stop).await?;
        let full = format!("refs/heads/{branch}");
        let exact = text(
            path,
            &[
                "for-each-ref",
                "--format=%(refname) %(objectname) %(symref)",
                &full,
            ],
            stop,
        )
        .await?;
        ensure(exact == format!("{full} {head} "))?;
    }
    ancestor(&loc.root, &m.base, &a.base_commit, stop).await?;
    ancestor(&loc.root, &a.base_commit, &a.result_commit, stop).await?;
    ancestor(&loc.root, &a.base_commit, &tip, stop).await?;
    if let Some(last) = &e.last_receipt {
        ancestor(&loc.root, last, &tip, stop).await?;
    }
    Ok(Observed { loc, tip })
}

pub(super) async fn retry_tip(root: &Path, check: &Retry, stop: &Stop) -> G<String> {
    let now = inspect(root, &check.evidence, stop).await?;
    if let Some(before) = &check.before {
        // An unproven write cannot be promoted by an unrelated tip (even
        // one containing the Worker). Restore the prior clean tip first.
        if check.uncertain {
            ensure(*before == now.tip)?;
        } else {
            ancestor(&now.loc.root, before, &now.tip, stop).await?;
        }
    }
    Ok(now.tip)
}

async fn detached(path: &Path, loc: &Location, stamp: &str, stop: &Stop) -> G<()> {
    ensure(
        git::stamp(path)? == stamp
            && git::location(path.to_owned(), stop).await?.common == loc.common,
    )?;
    let admin = PathBuf::from(text(path, &["rev-parse", "--absolute-git-dir"], stop).await?);
    ensure(git::exact(&admin)?.parent() == Some(loc.common.join("worktrees").as_path()))?;
    let head = text(path, &["rev-parse", "--verify", "HEAD"], stop).await?;
    let contents = read_file(&admin.join("HEAD"))?;
    ensure(git::oid(&head) && contents == format!("{head}\n").as_bytes())
}

async fn merge(
    temp: &Path,
    loc: &Location,
    stamp: &str,
    before: &str,
    result: &str,
    operation: &str,
    stop: &Stop,
) -> Result<String, Failure> {
    detached(temp, loc, stamp, stop).await?;
    safe_config(temp, stop).await?;
    ensure(text(temp, &["rev-parse", "--verify", "HEAD"], stop).await? == before)?;
    let base = text(temp, &["merge-base", before, result], stop).await?;
    if base == result {
        return Ok(before.into());
    }
    if base == before {
        return Ok(result.into());
    }
    let message = format!("Sakti Worker integration {operation}");
    let output = run(
        temp,
        &[
            "-c",
            "user.name=Sakti Host",
            "-c",
            "user.email=host@localhost",
            "-c",
            "rerere.enabled=false",
            "-c",
            "merge.autoStash=false",
            "-c",
            "merge.verifySignatures=false",
            "-c",
            "commit.gpgSign=false",
            "merge",
            "--strategy=ort",
            "--no-edit",
            "--no-gpg-sign",
            "--no-autostash",
            "--no-overwrite-ignore",
            "--no-verify",
            "-m",
            &message,
            "--",
            result,
        ],
        stop,
    )
    .await;
    detached(temp, loc, stamp, stop).await?;
    if output.is_err() {
        // Only a real unmerged index and this exact MERGE_HEAD prove conflict.
        // Never abort the Mission's or Worker's own in-progress operation.
        ensure(text(temp, &["rev-parse", "--verify", "MERGE_HEAD"], stop).await? == result)?;
        ensure(text(temp, &["rev-parse", "--verify", "HEAD"], stop).await? == before)?;
        ensure(
            !run(temp, &["ls-files", "--unmerged", "-z"], stop)
                .await?
                .is_empty(),
        )?;
        run(temp, &["merge", "--abort"], stop).await?;
        return Err(Failure::Conflict(before.into()));
    }
    let candidate = text(temp, &["rev-parse", "--verify", "HEAD"], stop).await?;
    let parents = text(temp, &["rev-list", "--parents", "-1", "HEAD"], stop).await?;
    ensure(git::oid(&candidate) && parents == format!("{candidate} {before} {result}"))?;
    Ok(candidate)
}

async fn guard_ignored_files(tree: &Path, stop: &Stop) -> G<()> {
    // Git's tracked/untracked readiness checks omit ignored files. Reject
    // them before updating the managed worktree so no local file is replaced.
    ensure(
        run(
            tree,
            &[
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "-z",
            ],
            stop,
        )
        .await?
        .is_empty(),
    )
}

pub(super) async fn prepare(root: &Path, job: &Job, stop: &Stop) -> Result<Plan, Failure> {
    let e = &job.evidence;
    let Observed { loc, tip: before } = inspect(root, e, stop).await?;
    ensure(job.expected.as_ref().is_none_or(|s| *s == before))?;
    if e.direct {
        return Ok(Plan {
            candidate: before.clone(),
            before,
        });
    }
    let mid = &e.build.key.mission_id;
    let parent = root.join("missions").join(mid).join("integrations");
    let temp = parent.join(&job.id);
    let path = temp.to_str().ok_or(E::PathTaken)?;
    ensure(!temp.starts_with(&loc.root) && !temp.starts_with(&loc.common))?;
    let dir = Dir::walk(&parent, true)?.reserve(&job.id)?;
    let stamp = dir.identity()?;
    ensure(git::stamp(&temp)? == stamp)?;
    run(
        &loc.root,
        &["worktree", "add", "--detach", "--", path, &before],
        stop,
    )
    .await?;
    let outcome = merge(
        &temp,
        &loc,
        &stamp,
        &before,
        &e.completed.result_commit,
        &job.id,
        stop,
    )
    .await;
    // Unlike worktree prune/force, removal is confined to this detached,
    // still-owned clean tree. On uncertainty leave it for inspection.
    detached(&temp, &loc, &stamp, stop).await?;
    run(&loc.root, &["worktree", "remove", "--", path], stop).await?;
    let candidate = outcome?;
    let tree = Path::new(&e.member().ok_or(E::WorktreeChanged)?.path);
    guard_ignored_files(tree, stop).await?;
    ensure(inspect(root, e, stop).await?.tip == before)?;
    Ok(Plan { before, candidate })
}

fn marker(job: &Job) -> String {
    format!("sakti-worker-integration:{}", job.id)
}

async fn authorized(service: &Service, job: &Job) -> G<()> {
    let job = job.clone();
    ensure(
        service
            .write(move |db| Box::pin(async move { store::authorized(db, &job).await }))
            .await
            .map_err(|_| E::WorktreeChanged)?,
    )
}

pub(super) async fn apply(service: &Service, job: &Job, stop: &Stop) -> G<()> {
    let root = service.root.as_path();
    let p = job.plan.as_ref().ok_or(E::WorktreeChanged)?;
    let e = &job.evidence;
    let m = e.member().ok_or(E::WorktreeChanged)?;
    let now = inspect(root, e, stop).await?;
    ensure(now.tip == p.before)?;
    if p.before == p.candidate {
        return Ok(());
    }
    let tree = Path::new(&m.path);
    guard_ignored_files(tree, stop).await?;
    let reference = format!("refs/heads/{}", m.branch);
    // Two-tree read-tree refuses local edits instead of overwriting them.
    // If the subsequent CAS loses, never reset/restore an uncertain index.
    authorized(service, job).await?;
    run(
        tree,
        &["read-tree", "-m", "-u", &p.before, &p.candidate],
        stop,
    )
    .await?;
    let identity = member_tree(m, &p.before);
    verify_identity(&now.loc, tree, &identity, &m.directory, stop).await?;
    ensure(registration(&now.loc, tree, &identity, stop).await?)?;
    run(
        tree,
        &["diff-index", "--cached", "--quiet", &p.candidate, "--"],
        stop,
    )
    .await?;
    run(tree, &["diff-files", "--quiet", "--"], stop).await?;
    authorized(service, job).await?;
    run(
        tree,
        &[
            "update-ref",
            "--no-deref",
            "--create-reflog",
            "-m",
            &marker(job),
            &reference,
            &p.candidate,
            &p.before,
        ],
        stop,
    )
    .await?;
    Ok(())
}

pub(super) async fn prove(root: &Path, job: &Job, stop: &Stop) -> G<()> {
    let p = job.plan.as_ref().ok_or(E::WorktreeChanged)?;
    let e = &job.evidence;
    let m = e.member().ok_or(E::WorktreeChanged)?;
    let now = inspect(root, e, stop).await?;
    ensure(now.tip == p.candidate)?;
    ancestor(&now.loc.root, &p.before, &now.tip, stop).await?;
    ancestor(&now.loc.root, &e.completed.result_commit, &now.tip, stop).await?;
    if p.before != p.candidate {
        // A descendant, or even the right OID restored by an unrelated
        // operation, is insufficient. A missing/expired log fails closed.
        let reference = format!("refs/heads/{}", m.branch);
        let witness = text(
            &now.loc.root,
            &[
                "-c",
                "log.showSignature=false",
                "reflog",
                "show",
                "-1",
                "--format=%H%x09%gs",
                &reference,
            ],
            stop,
        )
        .await?;
        ensure(witness == format!("{}\t{}", p.candidate, marker(job)))?;
        ensure(git::tip(&now.loc.root, &reference, stop).await? == p.candidate)?;
    }
    Ok(())
}
