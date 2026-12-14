//! All Git commands use the Build runner (empty environment, no hooks/network,
//! capped output, timeout, process-group cancellation and explicit reaping).
use super::{
    Service,
    store::{self, Evidence, Job, Member, Plan, Retry},
};
use crate::builds::{
    git::{self, G, Location, Stop, run, text},
    prepare::{registration, verify, verify_identity},
    projection::{Dir, REVIEW_REPORT},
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

fn projection(e: &Evidence, m: &Member) -> G<()> {
    let key = &e.build.key;
    let path = Path::new(&m.path)
        .join(".agents/missions")
        .join(&key.mission_id);
    let dir = Dir::walk(&path, false)?;
    ensure(dir.identity()? == m.projection)?;
    let spec = &e.build.spec.content;
    let appendix = spec
        .projects
        .iter()
        .find(|p| p.project_id == m.id)
        .map_or("No repository-specific appendix.\n", |p| {
            p.markdown.as_str()
        });
    ensure(read_file(&path.join("SPEC.md"))? == spec.markdown.as_bytes())?;
    ensure(read_file(&path.join("PROJECT.md"))? == appendix.as_bytes())?;
    let manifest: serde_json::Value =
        serde_json::from_slice(&read_file(&path.join("manifest.json"))?)
            .map_err(|_| E::WorktreeChanged)?;
    ensure(
        manifest
            == serde_json::json!({
                "mission_id": key.mission_id, "project_id": m.id, "build_id": key.build_id,
                "specification_revision": key.spec_revision, "base_branch": m.base_branch,
                "base_commit": m.base,
            }),
    )?;
    ensure(git::stamp(&path)? == m.projection)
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
    let worker = mission.join("workers").join(id);
    let loc: Location = serde_json::from_str(&m.location).map_err(|_| E::ProjectUnavailable)?;
    ensure(
        Path::new(&m.path) == tree
            && Path::new(&e.path) == worker
            && e.branch == format!("sakti/w/{mid}/{id}")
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
    projection(e, m)?;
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

async fn protect_projection(tree: &Path, mission: &str, candidate: &str, stop: &Stop) -> G<()> {
    // Reject both tracked copies and a blob/symlink replacing a parent.
    let rel = format!(".agents/missions/{mission}");
    let files = run(
        tree,
        &["ls-tree", "-rz", "--name-only", candidate, "--", ".agents"],
        stop,
    )
    .await?;
    let prefix = format!("{rel}/");
    for file in files.split(|b| *b == 0) {
        ensure(
            file != b".agents"
                && file != b".agents/missions"
                && file != rel.as_bytes()
                && !file.starts_with(prefix.as_bytes()),
        )?;
    }
    // Explicitly fence ignored collisions too; the Build projection is the
    // sole private output expected in an integration target.
    let ignored = run(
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
    .await?;
    let allowed =
        ["SPEC.md", "PROJECT.md", "manifest.json", REVIEW_REPORT].map(|n| format!("{prefix}{n}"));
    for path in ignored.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        ensure(allowed.iter().any(|s| s.as_bytes() == path))?;
    }
    Ok(())
}

pub(super) async fn prepare(root: &Path, job: &Job, stop: &Stop) -> Result<Plan, Failure> {
    let e = &job.evidence;
    let Observed { loc, tip: before } = inspect(root, e, stop).await?;
    ensure(job.expected.as_ref().is_none_or(|s| *s == before))?;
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
    protect_projection(tree, mid, &candidate, stop).await?;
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
            .db(move |db| store::authorized(db, &job))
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
    protect_projection(tree, &e.build.key.mission_id, &p.candidate, stop).await?;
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
    projection(e, m)?;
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
