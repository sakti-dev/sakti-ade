//! Contract Freeze: the checked Mission-branch commit Max Workers may build from.
//!
//! Max Parallel publishes the shared interfaces in one dedicated commit per
//! Project on top of the approved specification commit. Launch verifies that
//! commit through Git and stores its receipt with the authorized plan; a Worker
//! claim reads the receipt back and proves, before any Worker worktree exists,
//! that the Mission branch still starts from exactly that commit.
//!
//! The Host-owned publication path is mounted by the `orchestration.freeze`
//! Leader binding; until that binding lands, this module's unpublished helpers
//! must not fail the strict warning run.
#![allow(
    dead_code,
    reason = "The orchestration.freeze Leader binding mounts the Host-owned commit path"
)]
use super::{
    DB, Error, Res,
    git::{self, Stop},
    prepare,
};
use crate::builds::git::Location;
use reylo::sqlx::{self, SqliteConnection};
use sakti_protocol::{
    BuildWorktree, OrchestrationMode, OrchestrationModes, OrchestrationStep,
    OrchestrationSubmission, WorktreePreparationStatus,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    future::Future,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    pin::Pin,
};

/// Max is approved but the dedicated freeze commit does not exist yet.
pub(super) const PENDING: &str = "contract_freeze_pending";

/// A commit exists but it is not a single checked freeze commit for the plan.
pub(super) const INVALID: &str = "contract_freeze_invalid";

/// Max needs an approved check script before a freeze can be called checked.
#[allow(
    dead_code,
    reason = "Mounted by the orchestration.freeze Leader binding"
)]
pub(crate) use git::CHECK_REQUIRED;

const MAX_PATHS: usize = 128;
const MAX_PATH_BYTES: usize = 1024;
const MAX_SPAN: usize = 16 * 1024;

/// One Project's checked freeze commit, stored with the accepted launch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Receipt {
    pub step_id: String,
    pub project_id: String,
    /// Approved specification commit the freeze is based on.
    pub base_commit: String,
    /// Dedicated Mission-branch commit that publishes the shared contracts.
    pub commit: String,
    /// Repository-relative paths the freeze commit changes.
    pub paths: Vec<String>,
    /// Host-executed check that passed on exactly `commit`.
    pub check: CheckReceipt,
}

/// A Host-run check bound to the tree it proved.
///
/// Git shape alone never satisfies a freeze: the Host executes the approved
/// script against the exact candidate commit and records its status and output
/// digest here. `checked_commit` must equal `Receipt::commit`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CheckReceipt {
    pub script: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script_sha256: Option<String>,
    pub checked_commit: String,
    pub exit_code: i32,
    pub output_sha256: String,
}

impl CheckReceipt {
    pub(crate) fn passed(&self) -> bool {
        self.exit_code == 0
            && portable(&self.script)
            && git::oid(&self.checked_commit)
            && self.output_sha256.len() == 64
            && self
                .output_sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }
}

impl Receipt {
    fn valid(&self) -> bool {
        !self.step_id.is_empty()
            && self.step_id.len() <= 64
            && self
                .step_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            && super::id(&self.project_id).ok().as_ref() == Some(&self.project_id)
            && git::oid(&self.base_commit)
            && git::oid(&self.commit)
            && self.commit != self.base_commit
            && !self.paths.is_empty()
            && self.paths.len() <= MAX_PATHS
            && self.paths.iter().all(|path| portable(path))
            && self.paths.iter().map(String::len).sum::<usize>() <= MAX_SPAN
            && self.check.passed()
            && self.check.checked_commit == self.commit
    }
}

#[derive(Clone)]
struct Member {
    build_id: String,
    project_id: String,
    base_commit: String,
    branch: String,
    location: Location,
    path: PathBuf,
    directory_id: String,
}

impl Member {
    fn worktree(&self, base_commit: &str) -> BuildWorktree {
        BuildWorktree {
            project_id: self.project_id.clone(),
            base_branch: String::new(),
            base_commit: base_commit.to_owned(),
            branch: self.branch.clone(),
            path: self.path.to_str().map(str::to_owned),
            status: WorktreePreparationStatus::Ready,
            error_code: None,
        }
    }

    fn root(&self) -> &Path {
        &self.location.root
    }

    fn branch_ref(&self) -> String {
        format!("refs/heads/{}", self.branch)
    }
}

type MemberRow = (String, String, String, String, String, String, String);

const MEMBER: &str =
    "SELECT b.build_id,m.project_id,m.base_commit,m.branch,m.location,m.path,m.directory_id
     FROM build_members m JOIN build_authorizations b USING(build_id)
     WHERE b.mission_id=? AND b.revision=? AND b.state='ready'
       AND m.project_id=? AND m.state='ready'";
const MEMBER_BY_BUILD: &str =
    "SELECT b.build_id,m.project_id,m.base_commit,m.branch,m.location,m.path,m.directory_id
     FROM build_members m JOIN build_authorizations b USING(build_id)
     WHERE b.build_id=? AND m.project_id=? AND m.state='ready'";

fn decode_member(row: Option<MemberRow>) -> Option<Member> {
    let (build_id, project_id, base_commit, branch, location, path, directory_id) = row?;
    if !git::oid(&base_commit)
        || !git::branch(&format!("refs/heads/{branch}"))
        || directory_id.is_empty()
    {
        return None;
    }
    Some(Member {
        build_id,
        project_id,
        base_commit,
        branch,
        location: serde_json::from_str(&location).ok()?,
        path: PathBuf::from(path),
        directory_id,
    })
}

async fn member_mission(
    db: &mut SqliteConnection,
    mission: &str,
    revision: u32,
    project: &str,
) -> Res<Member> {
    let row: Option<MemberRow> = sqlx::query_as(MEMBER)
        .bind(mission)
        .bind(revision)
        .bind(project)
        .fetch_optional(&mut *db)
        .await?;
    decode_member(row).ok_or(Error::Code(INVALID))
}

async fn member_build(db: &mut SqliteConnection, build: &str, project: &str) -> Res<Member> {
    let row: Option<MemberRow> = sqlx::query_as(MEMBER_BY_BUILD)
        .bind(build)
        .bind(project)
        .fetch_optional(&mut *db)
        .await?;
    decode_member(row).ok_or(Error::Code(INVALID))
}

const APPROVED: &str = "SELECT payload FROM build_operations WHERE build_id=? AND kind='approve'";

#[derive(Deserialize)]
struct Reviewed {
    #[serde(default)]
    specify_commits: BTreeMap<String, String>,
}

/// The reviewed specification commit preparation pinned for one Project.
///
/// `build_members.base_commit` stays at the human-approved base; preparation may
/// advance the Mission branch to the reviewed document commit recorded here.
/// Database only: settlement runs inside the write transaction and never runs Git.
async fn prepared(db: &mut SqliteConnection, member: &Member) -> Res<String> {
    prepared_project_commit(
        db,
        &member.build_id,
        &member.project_id,
        &member.base_commit,
    )
    .await
    .map_err(|_| Error::Code(INVALID))
}

pub(crate) async fn prepared_project_commit(
    db: &mut SqliteConnection,
    build: &str,
    project: &str,
    fallback: &str,
) -> sqlx::Result<String> {
    let raw: Option<String> = sqlx::query_scalar(APPROVED)
        .bind(build)
        .fetch_optional(&mut *db)
        .await?;
    let pinned = match raw {
        Some(raw) => {
            let mut reviewed: Reviewed =
                serde_json::from_str(&raw).map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
            reviewed.specify_commits.remove(project)
        }
        None => None,
    };
    match pinned {
        Some(pinned) if git::oid(&pinned) => Ok(pinned),
        Some(_) => Err(sqlx::Error::Protocol(
            "Invalid prepared Project commit".into(),
        )),
        None => Ok(fallback.to_owned()),
    }
}

/// The approved specification's Host check script for one Build.
///
/// Max never accepts an author- or model-selected command: the script must be
/// the one the human approved with this specification revision.
async fn approved_check(
    db: &mut SqliteConnection,
    build: &str,
    project: &str,
) -> Res<(
    sakti_protocol::VerificationCheck,
    Option<sakti_protocol::VerificationCheckSnapshot>,
)> {
    let raw: Option<String> =
        sqlx::query_scalar("SELECT specification FROM build_authorizations WHERE build_id=?")
            .bind(build)
            .fetch_optional(&mut *db)
            .await?;
    let specification: sakti_protocol::SpecificationRevision =
        serde_json::from_str(&raw.ok_or(DB)?).map_err(|_| DB)?;
    let snapshot = git::approved_check_snapshot(db, build, project, &specification)
        .await
        .map_err(Error::Code)?;
    let check = specification
        .content
        .verification_check
        .ok_or(Error::Code(CHECK_REQUIRED))?;
    if !check.is_valid() {
        return Err(Error::Code(INVALID));
    }
    Ok((check, snapshot))
}

fn matches_check(
    receipt: &CheckReceipt,
    check: &sakti_protocol::VerificationCheck,
    snapshot: Option<&sakti_protocol::VerificationCheckSnapshot>,
) -> bool {
    receipt.passed()
        && receipt.script == check.script
        && receipt.script_sha256.as_deref() == snapshot.map(|snapshot| snapshot.sha256.as_str())
}

/// Freeze steps of one approved plan, in plan order.
fn freeze_steps(modes: &OrchestrationModes, mode: OrchestrationMode) -> Vec<(&str, &str)> {
    modes
        .steps(mode)
        .iter()
        .filter_map(|step| match step {
            OrchestrationStep::ContractFreeze { id, project_id, .. } => {
                Some((id.as_str(), project_id.as_str()))
            }
            _ => None,
        })
        .collect()
}

/// Verify every Max freeze step and return its checked receipt.
///
/// Only a clean Mission worktree whose branch is exactly one dedicated,
/// non-merge commit on top of the reviewed specification commit qualifies. An
/// uncommitted freeze stays `contract_freeze_pending`; a changed shape or an
/// unreadable worktree is `contract_freeze_invalid`.
pub(super) async fn checked(
    db: &mut SqliteConnection,
    mission: &str,
    selection: &super::selection::Selection,
) -> Res<Vec<Receipt>> {
    if selection.mode != OrchestrationMode::Max {
        return Ok(Vec::new());
    }
    let steps = freeze_steps(&selection.modes, selection.mode);
    if steps.is_empty() {
        return Err(Error::Code(INVALID));
    }
    let (_keep, stop) = tokio::sync::watch::channel(false);
    let checks = checks_sqlx(db, mission).await?;
    let mut receipts = Vec::with_capacity(steps.len());
    let mut projects = BTreeSet::new();
    for (step_id, project) in steps {
        if !projects.insert(project.to_owned()) {
            return Err(Error::Code(INVALID));
        }
        let member = member_mission(db, mission, selection.revision, project).await?;
        let base = prepared(db, &member).await?;
        // The pinned specification commit may only extend the approved base.
        if base != member.base_commit
            && !ancestor(member.root(), &member.base_commit, &base, &stop).await?
        {
            return Err(Error::Code(INVALID));
        }
        let (commit, paths) = dedicated(&member, &base, &stop).await?;
        // A checked commit is only a receipt together with the Host check that
        // passed on exactly that tree. A bare commit stays pending.
        let check = checks.get(step_id).cloned().ok_or(Error::Code(PENDING))?;
        let (approved, snapshot) = approved_check(db, &member.build_id, project).await?;
        if !matches_check(&check, &approved, snapshot.as_ref()) || check.checked_commit != commit {
            return Err(Error::Code(INVALID));
        }
        receipts.push(Receipt {
            step_id: step_id.to_owned(),
            project_id: project.to_owned(),
            base_commit: base,
            commit,
            paths,
            check,
        });
    }
    Ok(receipts)
}

/// Exactly one dedicated, non-merge commit and a clean worktree.
async fn dedicated(member: &Member, base: &str, stop: &Stop) -> Res<(String, Vec<String>)> {
    prepare::verify_identity(
        &member.location,
        &member.path,
        &member.worktree(base),
        &member.directory_id,
        stop,
    )
    .await
    .map_err(|_| Error::Code(INVALID))?;
    let tip = git::tip(member.root(), &member.branch_ref(), stop)
        .await
        .map_err(|_| Error::Code(INVALID))?;
    if tip == base {
        return Err(Error::Code(PENDING));
    }
    let range = format!("{base}..{tip}");
    if count(member.root(), &["rev-list", "--count", &range], stop).await? != 1
        || count(
            member.root(),
            &["rev-list", "--merges", "--count", &range],
            stop,
        )
        .await?
            != 0
    {
        return Err(Error::Code(INVALID));
    }
    let parent = git::text(
        member.root(),
        &["rev-parse", "--verify", &format!("{tip}^")],
        stop,
    )
    .await
    .map_err(|_| Error::Code(INVALID))?;
    if parent != base {
        return Err(Error::Code(INVALID));
    }
    let paths = changed(member, base, &tip, stop).await?;
    clean(member, stop).await?;
    if !prepare::registration(&member.location, &member.path, &member.worktree(&tip), stop)
        .await
        .map_err(|_| Error::Code(INVALID))?
    {
        return Err(Error::Code(INVALID));
    }
    Ok((tip, paths))
}

async fn ancestor(root: &Path, old: &str, new: &str, stop: &Stop) -> Res<bool> {
    Ok(
        git::run(root, &["merge-base", "--is-ancestor", old, new], stop)
            .await
            .is_ok(),
    )
}

async fn count(root: &Path, args: &[&str], stop: &Stop) -> Res<usize> {
    git::text(root, args, stop)
        .await
        .map_err(|_| Error::Code(INVALID))?
        .parse()
        .map_err(|_| Error::Code(INVALID))
}

/// Bounded, portable repository-relative paths the freeze commit changes.
async fn changed(member: &Member, base: &str, tip: &str, stop: &Stop) -> Res<Vec<String>> {
    let raw = git::run(
        member.root(),
        &[
            "diff-tree",
            "--no-commit-id",
            "--name-only",
            "-r",
            "-z",
            base,
            tip,
        ],
        stop,
    )
    .await
    .map_err(|_| Error::Code(INVALID))?;
    let mut paths = Vec::new();
    let mut span = 0_usize;
    for path in raw.split(|byte| *byte == 0).filter(|path| !path.is_empty()) {
        let path = std::str::from_utf8(path).map_err(|_| Error::Code(INVALID))?;
        if !portable(path) || paths.len() == MAX_PATHS {
            return Err(Error::Code(INVALID));
        }
        span += path.len();
        if span > MAX_SPAN {
            return Err(Error::Code(INVALID));
        }
        paths.push(path.to_owned());
    }
    if paths.is_empty() {
        Err(Error::Code(INVALID))
    } else {
        Ok(paths)
    }
}

fn portable(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= MAX_PATH_BYTES
        && !path.contains('\0')
        && !path.contains('\\')
        && !path.starts_with('/')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
        && !path
            .split('/')
            .any(|part| part.eq_ignore_ascii_case(".git"))
}

async fn clean(member: &Member, stop: &Stop) -> Res<()> {
    git::no_filters(&member.path, stop)
        .await
        .map_err(|_| Error::Code(INVALID))?;
    let status = git::run(
        &member.path,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
        stop,
    )
    .await
    .map_err(|_| Error::Code(INVALID))?;
    if status.is_empty() {
        Ok(())
    } else {
        Err(Error::Code(PENDING))
    }
}

const RECEIPT: &str = "SELECT json_extract(o.payload,'$.contract_freeze')
     FROM slice_generations g
     JOIN build_authorizations b USING(build_id)
     JOIN specify_operations o
       ON o.kind='turn' AND o.mission_id=b.mission_id AND o.result_key=g.operation_id
     WHERE g.build_id=?";

fn decode(raw: &str) -> Res<Vec<Receipt>> {
    let receipts: Vec<Receipt> = serde_json::from_str(raw).map_err(|_| Error::Code(INVALID))?;
    if receipts.len() > 8 || receipts.iter().any(|receipt| !receipt.valid()) {
        return Err(Error::Code(INVALID));
    }
    Ok(receipts)
}

pub(super) async fn stored(db: &mut SqliteConnection, build: &str) -> Res<Option<Vec<Receipt>>> {
    let raw: Option<Option<String>> = sqlx::query_scalar(RECEIPT)
        .bind(build)
        .fetch_optional(&mut *db)
        .await?;
    match raw {
        None | Some(None) => Ok(None),
        Some(Some(raw)) => decode(&raw).map(Some),
    }
}

/// Persist the checked receipts with the accepted orchestration plan.
///
/// Runs in the launch tool call, outside the turn-settlement transaction, so a
/// failure here still refuses the launch instead of holding a write lock.
pub(super) async fn record(
    db: &mut SqliteConnection,
    mission: &str,
    receipts: &[Receipt],
) -> Res<()> {
    if receipts.is_empty() {
        return Ok(());
    }
    let raw = serde_json::to_string(receipts).map_err(|_| DB)?;
    let changed = sqlx::query(
        "UPDATE specify_operations SET payload=json_set(payload,'$.contract_freeze',json(?1))
         WHERE kind='turn' AND mission_id=?2 AND result_key=(
             SELECT operation_id FROM slice_generations g
             JOIN build_authorizations b USING(build_id) WHERE b.mission_id=?2)",
    )
    .bind(raw)
    .bind(mission)
    .execute(&mut *db)
    .await?
    .rows_affected();
    if changed == 1 { Ok(()) } else { Err(DB) }
}

const CHECKS: &str = "SELECT json_extract(o.payload,'$.contract_freeze_checks')
     FROM slice_generations g
     JOIN build_authorizations b USING(build_id)
     JOIN specify_operations o
       ON o.kind='turn' AND o.mission_id=b.mission_id AND o.result_key=g.operation_id
     WHERE b.mission_id=?";

async fn checks_sqlx(
    db: &mut SqliteConnection,
    mission: &str,
) -> Res<BTreeMap<String, CheckReceipt>> {
    let raw: Option<Option<String>> = sqlx::query_scalar(CHECKS)
        .bind(mission)
        .fetch_optional(&mut *db)
        .await?;
    match raw {
        None | Some(None) => Ok(BTreeMap::new()),
        Some(Some(raw)) => serde_json::from_str(&raw).map_err(|_| Error::Code(INVALID)),
    }
}

async fn record_check(
    db: &mut SqliteConnection,
    mission: &str,
    step_id: &str,
    check: &CheckReceipt,
) -> Res<()> {
    let raw = serde_json::to_string(check).map_err(|_| DB)?;
    let changed = sqlx::query(
        "UPDATE specify_operations SET payload=json_set(payload,
             '$.\"contract_freeze_checks\".\"' || ?1 || '\"', json(?2))
         WHERE kind='turn' AND mission_id=?3 AND result_key=(
             SELECT operation_id FROM slice_generations g
             JOIN build_authorizations b USING(build_id) WHERE b.mission_id=?3)",
    )
    .bind(step_id)
    .bind(raw)
    .bind(mission)
    .execute(&mut *db)
    .await?
    .rows_affected();
    if changed == 1 { Ok(()) } else { Err(DB) }
}

/// Host-owned commit of the freeze author's scoped changes.
///
/// The approved Mission worktree is the only checkout touched, exactly `paths`
/// are staged through a private index, and the candidate commit object is
/// created before the Host check runs. The Mission ref moves only when that
/// check passed on the same commit. Returns the durable receipt plus check.
#[allow(
    dead_code,
    reason = "Mounted by the orchestration.freeze Leader binding"
)]
pub(crate) type CheckFuture<'a> =
    Pin<Box<dyn Future<Output = Result<CheckReceipt, String>> + Send + 'a>>;

/// The Host-approved check the runner must execute.
///
/// The script comes from the approved specification revision, never from the
/// freeze author's prose or a model-selected command.
#[allow(
    dead_code,
    reason = "Mounted by the orchestration.freeze Leader binding"
)]
pub(crate) struct ApprovedCheck {
    pub script: sakti_protocol::VerificationCheck,
    pub snapshot: Option<sakti_protocol::VerificationCheckSnapshot>,
    /// Pinned Build base whose tree holds the approved script.
    pub base_commit: String,
    /// Unpublished candidate commit the check must prove.
    pub commit: String,
}

#[allow(
    dead_code,
    reason = "Mounted by the orchestration.freeze Leader binding"
)]
pub(crate) async fn publish<'a>(
    db: &mut SqliteConnection,
    mission: &str,
    step_id: &str,
    paths: &[String],
    check: impl FnOnce(ApprovedCheck) -> CheckFuture<'a>,
    stop: &Stop,
) -> Result<Receipt, &'static str> {
    publish_inner(db, mission, step_id, paths, check, stop)
        .await
        .map_err(|error| match error {
            Error::Code(code) => code,
            _ => INVALID,
        })
}

async fn publish_inner<'a>(
    db: &mut SqliteConnection,
    mission: &str,
    step_id: &str,
    paths: &[String],
    check: impl FnOnce(ApprovedCheck) -> CheckFuture<'a>,
    stop: &Stop,
) -> Res<Receipt> {
    let scoped = scope(paths)?;
    let selection = super::selection::approved(&mut *db, mission)
        .await?
        .ok_or(Error::Code(INVALID))?;
    if selection.mode != OrchestrationMode::Max {
        return Err(Error::Code(INVALID));
    }
    let project = freeze_steps(&selection.modes, selection.mode)
        .into_iter()
        .find(|(id, _)| *id == step_id)
        .map(|(_, project)| project.to_owned())
        .ok_or(Error::Code(INVALID))?;
    let member = member_mission(db, mission, selection.revision, &project).await?;
    let (approved, snapshot) = approved_check(db, &member.build_id, &project).await?;
    let base = prepared(db, &member).await?;
    if base != member.base_commit
        && !ancestor(member.root(), &member.base_commit, &base, stop).await?
    {
        return Err(Error::Code(INVALID));
    }
    prepare::verify_identity(
        &member.location,
        &member.path,
        &member.worktree(&base),
        &member.directory_id,
        stop,
    )
    .await
    .map_err(|_| Error::Code(INVALID))?;
    let admin = PathBuf::from(
        git::text(&member.path, &["rev-parse", "--absolute-git-dir"], stop)
            .await
            .map_err(|_| Error::Code(INVALID))?,
    );
    if git::exact(&admin).is_err()
        || admin.parent() != Some(member.location.common.join("worktrees").as_path())
    {
        return Err(Error::Code(INVALID));
    }
    git::no_filters(&member.path, stop)
        .await
        .map_err(|_| Error::Code(INVALID))?;
    ordinary(&member.path, &admin, stop).await?;
    let tip = git::tip(member.root(), &member.branch_ref(), stop)
        .await
        .map_err(|_| Error::Code(INVALID))?;
    if tip != base {
        // A retried publication returns the receipt it already produced.
        let checked = checks_sqlx(db, mission).await?.remove(step_id);
        if let (Ok((commit, paths)), Some(check)) = (dedicated(&member, &base, stop).await, checked)
            && commit == tip
            && check.checked_commit == commit
            && matches_check(&check, &approved, snapshot.as_ref())
        {
            return Ok(Receipt {
                step_id: step_id.to_owned(),
                project_id: project,
                base_commit: base,
                commit,
                paths,
                check,
            });
        }
        return Err(Error::Code(INVALID));
    }
    if !prepare::registration(
        &member.location,
        &member.path,
        &member.worktree(&base),
        stop,
    )
    .await
    .map_err(|_| Error::Code(INVALID))?
    {
        return Err(Error::Code(INVALID));
    }
    // The author may only leave scoped work uncommitted; a freeze is one commit.
    let touched = touched(&member, stop).await?;
    if touched.is_empty() {
        return Err(Error::Code(PENDING));
    }
    if !touched.is_subset(&scoped) {
        return Err(Error::Code(INVALID));
    }
    let temp = tempfile::TempDir::new_in(&admin).map_err(|_| Error::Code(INVALID))?;
    let index = temp.path().join("candidate");
    let Some((tree, changed)) = stage(&member, &index, &base, paths, stop).await? else {
        return Err(Error::Code(PENDING));
    };
    let target = git::indexed(
        &member.path,
        &[
            "-c",
            "commit.gpgSign=false",
            "commit-tree",
            &tree,
            "-p",
            &base,
            "-m",
            "Contract Freeze: checked shared contracts",
        ],
        stop,
        &index,
    )
    .await
    .map_err(|_| Error::Code(INVALID))?;
    let target = std::str::from_utf8(&target)
        .map_err(|_| Error::Code(INVALID))?
        .trim()
        .to_owned();
    if !git::oid(&target) {
        return Err(Error::Code(INVALID));
    }
    // Publish only what the Host check proved: the runner reads this exact
    // commit object from the shared object store before the ref moves.
    let receipt = check(ApprovedCheck {
        script: approved.clone(),
        snapshot: snapshot.clone(),
        base_commit: member.base_commit.clone(),
        commit: target.clone(),
    })
    .await
    .map_err(|error| match error.as_str() {
        "host_interrupted" => Error::Code("host_interrupted"),
        "verification_check_unavailable" => Error::Code("contract_freeze_check_unavailable"),
        "verification_check_timeout" => Error::Code("contract_freeze_check_timeout"),
        _ => Error::Code(INVALID),
    })?;
    if receipt.exit_code != 0 {
        return Err(Error::Code("contract_freeze_check_failed"));
    }
    if !matches_check(&receipt, &approved, snapshot.as_ref()) || receipt.checked_commit != target {
        return Err(Error::Code(INVALID));
    }
    let mut lock = Locks {
        source: index.clone(),
        head: admin.join("HEAD.lock"),
        index: admin.join("index.lock"),
        uncertain: false,
    };
    fs::hard_link(&index, &lock.index).map_err(|_| Error::Code(INVALID))?;
    fs::hard_link(&index, &lock.head).map_err(|_| Error::Code(INVALID))?;
    ordinary(&member.path, &admin, stop).await?;
    prepare::verify_identity(
        &member.location,
        &member.path,
        &member.worktree(&base),
        &member.directory_id,
        stop,
    )
    .await
    .map_err(|_| Error::Code(INVALID))?;
    if stage(&member, &temp.path().join("verify"), &base, paths, stop)
        .await?
        .is_none_or(|(again, _)| again != tree)
    {
        return Err(Error::Code(INVALID));
    }
    if *stop.borrow() {
        return Err(Error::Code(INVALID));
    }
    if git::tip(member.root(), &member.branch_ref(), stop)
        .await
        .map_err(|_| Error::Code(INVALID))?
        != base
    {
        return Err(Error::Code(INVALID));
    }
    // Save the proof before moving the ref. Launch still requires the matching
    // registered commit and a clean worktree, so a candidate alone cannot launch.
    record_check(db, mission, step_id, &receipt).await?;
    lock.uncertain = true;
    if git::run(
        &member.location.root,
        &[
            "update-ref",
            "--no-deref",
            &member.branch_ref(),
            &target,
            &base,
        ],
        stop,
    )
    .await
    .is_err()
    {
        return Err(Error::Code(INVALID));
    }
    if !identical(&index, &lock.head) || !identical(&index, &lock.index) {
        return Err(Error::Code(INVALID));
    }
    fs::rename(&lock.index, admin.join("index")).map_err(|_| Error::Code(INVALID))?;
    lock.uncertain = false;
    if !prepare::registration(
        &member.location,
        &member.path,
        &member.worktree(&target),
        stop,
    )
    .await
    .map_err(|_| Error::Code(INVALID))?
    {
        return Err(Error::Code(INVALID));
    }
    if !git::run(
        &member.path,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
        stop,
    )
    .await
    .map_err(|_| Error::Code(INVALID))?
    .is_empty()
    {
        return Err(Error::Code(INVALID));
    }
    Ok(Receipt {
        step_id: step_id.to_owned(),
        project_id: project,
        base_commit: base,
        commit: target,
        paths: changed,
        check: receipt,
    })
}

fn scope(paths: &[String]) -> Res<BTreeSet<String>> {
    let mut scoped = BTreeSet::new();
    let mut span = 0_usize;
    if paths.is_empty() || paths.len() > MAX_PATHS {
        return Err(Error::Code(INVALID));
    }
    for path in paths {
        if !portable(path) || !scoped.insert(path.clone()) {
            return Err(Error::Code(INVALID));
        }
        span += path.len();
        if span > MAX_SPAN {
            return Err(Error::Code(INVALID));
        }
    }
    Ok(scoped)
}

/// Every path whose worktree content differs from the prepared base.
async fn touched(member: &Member, stop: &Stop) -> Res<BTreeSet<String>> {
    let mut paths = BTreeSet::new();
    for raw in [
        git::run(
            &member.path,
            &[
                "diff",
                "--name-only",
                "-z",
                "--no-ext-diff",
                "--no-textconv",
                "HEAD",
                "--",
            ],
            stop,
        )
        .await
        .map_err(|_| Error::Code(INVALID))?,
        git::run(
            &member.path,
            &["ls-files", "-o", "--exclude-standard", "-z"],
            stop,
        )
        .await
        .map_err(|_| Error::Code(INVALID))?,
    ] {
        for path in raw.split(|byte| *byte == 0).filter(|path| !path.is_empty()) {
            let path = std::str::from_utf8(path).map_err(|_| Error::Code(INVALID))?;
            if !portable(path) {
                return Err(Error::Code(INVALID));
            }
            paths.insert(path.to_owned());
        }
    }
    Ok(paths)
}

/// Stage exactly the scoped worktree paths through a private index.
async fn stage(
    member: &Member,
    index: &Path,
    parent: &str,
    paths: &[String],
    stop: &Stop,
) -> Res<Option<(String, Vec<String>)>> {
    git::indexed(&member.path, &["read-tree", parent], stop, index)
        .await
        .map_err(|_| Error::Code(INVALID))?;
    let mut add = vec!["add", "-A", "--"];
    add.extend(paths.iter().map(String::as_str));
    git::indexed(&member.path, &add, stop, index)
        .await
        .map_err(|_| Error::Code(INVALID))?;
    let raw = git::indexed(
        &member.path,
        &[
            "diff",
            "--cached",
            "--raw",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            parent,
            "--",
        ],
        stop,
        index,
    )
    .await
    .map_err(|_| Error::Code(INVALID))?;
    let scoped: BTreeSet<&str> = paths.iter().map(String::as_str).collect();
    let mut changed = Vec::new();
    let mut fields = raw.split(|byte| *byte == 0);
    loop {
        let Some(meta) = fields.next() else {
            return Err(Error::Code(INVALID));
        };
        if meta.is_empty() {
            if fields.next().is_some() {
                return Err(Error::Code(INVALID));
            }
            break;
        }
        let mut modes = meta
            .strip_prefix(b":")
            .ok_or(Error::Code(INVALID))?
            .split(|byte| *byte == b' ');
        for _ in 0..2 {
            if !matches!(modes.next(), Some(b"000000" | b"100644" | b"100755")) {
                return Err(Error::Code(INVALID));
            }
        }
        let path = std::str::from_utf8(fields.next().ok_or(Error::Code(INVALID))?)
            .map_err(|_| Error::Code(INVALID))?;
        if !portable(path) || !scoped.contains(path) || changed.len() == MAX_PATHS {
            return Err(Error::Code(INVALID));
        }
        changed.push(path.to_owned());
    }
    if changed.is_empty() {
        return Ok(None);
    }
    let tree = git::indexed(&member.path, &["write-tree"], stop, index)
        .await
        .map_err(|_| Error::Code(INVALID))?;
    let tree = std::str::from_utf8(&tree)
        .map_err(|_| Error::Code(INVALID))?
        .trim()
        .to_owned();
    if !git::oid(&tree) {
        return Err(Error::Code(INVALID));
    }
    Ok(Some((tree, changed)))
}

async fn ordinary(cwd: &Path, admin: &Path, stop: &Stop) -> Res<()> {
    for name in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "BISECT_START",
        "MERGE_AUTOSTASH",
        "AUTO_MERGE",
    ] {
        match admin.join(name).symlink_metadata() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(Error::Code(INVALID)),
        }
    }
    for args in [
        &[
            "diff",
            "--cached",
            "--no-ext-diff",
            "--no-textconv",
            "--name-only",
            "-z",
            "HEAD",
            "--",
        ][..],
        &["ls-files", "-u", "-z"][..],
    ] {
        if !git::run(cwd, args, stop)
            .await
            .map_err(|_| Error::Code(INVALID))?
            .is_empty()
        {
            return Err(Error::Code(INVALID));
        }
    }
    Ok(())
}

fn identical(a: &Path, b: &Path) -> bool {
    matches!((a.symlink_metadata(), b.symlink_metadata()),
        (Ok(a), Ok(b)) if a.is_file() && b.is_file() && a.ino() == b.ino() && a.dev() == b.dev())
}

struct Locks {
    source: PathBuf,
    index: PathBuf,
    head: PathBuf,
    uncertain: bool,
}

impl Drop for Locks {
    fn drop(&mut self) {
        if self.uncertain {
            return;
        }
        for path in [&self.head, &self.index] {
            if identical(&self.source, path) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

/// Settlement re-checks the stored receipt without Git; dispatch proves the
/// commit itself before the first Worker worktree is reserved.
pub(super) async fn stored_checked(
    db: &mut SqliteConnection,
    mission: &str,
    selection: &super::selection::Selection,
) -> Res<Vec<Receipt>> {
    if selection.mode != OrchestrationMode::Max {
        return Ok(Vec::new());
    }
    let steps = freeze_steps(&selection.modes, selection.mode);
    let receipts = covered(db, mission, &steps).await?;
    let mut seen = BTreeSet::new();
    for receipt in &receipts {
        if !seen.insert(receipt.step_id.as_str()) {
            return Err(Error::Code(INVALID));
        }
        let member = member_mission(db, mission, selection.revision, &receipt.project_id).await?;
        if receipt.base_commit != prepared(db, &member).await? {
            return Err(Error::Code(INVALID));
        }
    }
    Ok(receipts)
}

async fn covered(
    db: &mut SqliteConnection,
    mission: &str,
    steps: &[(&str, &str)],
) -> Res<Vec<Receipt>> {
    let build: Option<String> =
        sqlx::query_scalar("SELECT build_id FROM build_authorizations WHERE mission_id=?")
            .bind(mission)
            .fetch_optional(&mut *db)
            .await?;
    let build = build.ok_or(DB)?;
    let Some(receipts) = stored(db, &build).await? else {
        return Err(Error::Code(PENDING));
    };
    if receipts.len() != steps.len() {
        return Err(Error::Code(INVALID));
    }
    for (step_id, project) in steps {
        let receipt = receipts
            .iter()
            .find(|receipt| receipt.step_id == *step_id)
            .ok_or(Error::Code(INVALID))?;
        if receipt.project_id != *project {
            return Err(Error::Code(INVALID));
        }
        let (check, snapshot) = approved_check(db, &build, project).await?;
        if !matches_check(&receipt.check, &check, snapshot.as_ref()) {
            return Err(Error::Code(INVALID));
        }
    }
    Ok(receipts)
}

/// The approved Max freeze plan for a Mission, or `None` for another mode.
async fn plan(db: &mut SqliteConnection, mission: &str) -> Res<Option<Vec<(String, String)>>> {
    // A pre-orchestration database keeps the pre-orchestration path.
    if !sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table'
                        AND name='orchestration_approvals')",
    )
    .fetch_one(&mut *db)
    .await?
    {
        return Ok(None);
    }
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT a.mode,s.payload FROM orchestration_approvals a
         JOIN orchestration_submissions s USING(mission_id,submission_id,revision)
         WHERE a.mission_id=?",
    )
    .bind(mission)
    .fetch_optional(&mut *db)
    .await?;
    let Some((mode, payload)) = row else {
        return Ok(None);
    };
    if mode != OrchestrationMode::Max.as_str() {
        return Ok(None);
    }
    let submission: OrchestrationSubmission = serde_json::from_str(&payload).map_err(|_| DB)?;
    let steps = freeze_steps(&submission.modes, OrchestrationMode::Max);
    if steps.is_empty() {
        return Err(Error::Code(INVALID));
    }
    let mut plan = Vec::with_capacity(steps.len());
    let mut projects = BTreeSet::new();
    for (step, project) in steps {
        if !projects.insert(project.to_owned()) {
            return Err(Error::Code(INVALID));
        }
        plan.push((step.to_owned(), project.to_owned()));
    }
    Ok(Some(plan))
}

async fn attempts(db: &mut SqliteConnection, build: &str) -> Res<bool> {
    Ok(sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM slice_attempts WHERE build_id=?)",
    )
    .bind(build)
    .fetch_one(&mut *db)
    .await?)
}

/// Prove the frozen commit before any Worker worktree is reserved.
///
/// Before the first attempt, every frozen Project must still sit exactly on its
/// receipt commit and every other Project on its reviewed base, so the first
/// Worker fan-out shares one commit pin. Later claims only require the receipt
/// commit to remain the first commit of the Mission branch, which integration
/// preserves.
async fn gate(
    db: &mut SqliteConnection,
    mission: &str,
    build: &str,
    project: &str,
    tip: &str,
    stop: &Stop,
) -> Res<()> {
    let Some(plan) = plan(db, mission).await? else {
        return Ok(());
    };
    let steps = plan
        .iter()
        .map(|(step, project)| (step.as_str(), project.as_str()))
        .collect::<Vec<_>>();
    let receipts = covered(db, mission, &steps).await?;
    let first = !attempts(db, build).await?;
    let mut frozen = false;
    for (step, frozen_project) in &steps {
        let receipt = receipts
            .iter()
            .find(|receipt| receipt.step_id == *step)
            .ok_or(Error::Code(INVALID))?;
        if receipt.project_id != *frozen_project {
            return Err(Error::Code(INVALID));
        }
        let member = member_build(db, build, frozen_project).await?;
        if receipt.base_commit != prepared(db, &member).await? {
            return Err(Error::Code(INVALID));
        }
        let current = if *frozen_project == project {
            tip.to_owned()
        } else {
            git::tip(member.root(), &member.branch_ref(), stop)
                .await
                .map_err(|_| Error::Code(INVALID))?
        };
        match first_commit(member.root(), &receipt.base_commit, &current, stop).await? {
            Some(commit) if commit == receipt.commit => {}
            _ => return Err(Error::Code(INVALID)),
        }
        if first {
            if current != receipt.commit {
                return Err(Error::Code(PENDING));
            }
            clean(&member, stop).await?;
        }
        if *frozen_project == project {
            frozen = true;
        }
    }
    if !frozen {
        // A Project without a freeze step has nothing to publish; the first
        // Worker may only cut from the reviewed specification commit.
        let member = member_build(db, build, project).await?;
        if first && tip != prepared(db, &member).await? {
            return Err(Error::Code(INVALID));
        }
    }
    Ok(())
}

/// First commit of a base..tip range when it is one non-merge commit on the base.
async fn first_commit(root: &Path, base: &str, tip: &str, stop: &Stop) -> Res<Option<String>> {
    if tip == base {
        return Ok(None);
    }
    let raw = git::run(
        root,
        &["rev-list", "--reverse", &format!("{base}..{tip}")],
        stop,
    )
    .await
    .map_err(|_| Error::Code(INVALID))?;
    let first = std::str::from_utf8(&raw)
        .map_err(|_| Error::Code(INVALID))?
        .lines()
        .next()
        .ok_or(Error::Code(INVALID))?;
    if !git::oid(first)
        || count(
            root,
            &["rev-list", "--count", &format!("{base}..{first}")],
            stop,
        )
        .await?
            != 1
        || count(
            root,
            &[
                "rev-list",
                "--merges",
                "--count",
                &format!("{base}..{first}"),
            ],
            stop,
        )
        .await?
            != 0
    {
        return Err(Error::Code(INVALID));
    }
    Ok(Some(first.to_owned()))
}

/// Dispatch gate called by the Worker scheduler before reserving a worktree.
pub(crate) async fn dispatch_gate(
    db: &mut SqliteConnection,
    mission: &str,
    build: &str,
    project: &str,
    tip: &str,
    stop: &Stop,
) -> Result<(), &'static str> {
    gate(db, mission, build, project, tip, stop)
        .await
        .map_err(|error| match error {
            Error::Code(code) => code,
            _ => INVALID,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receipt() -> Receipt {
        Receipt {
            step_id: "freeze".into(),
            project_id: "33333333-3333-4333-8333-333333333333".into(),
            base_commit: "a".repeat(40),
            commit: "b".repeat(40),
            paths: vec!["src/contract.ts".into(), "README.md".into()],
            check: CheckReceipt {
                script: "scripts/typecheck.sh".into(),
                script_sha256: None,
                checked_commit: "b".repeat(40),
                exit_code: 0,
                output_sha256: "c".repeat(64),
            },
        }
    }

    fn invalid(mutate: impl FnOnce(&mut Receipt)) -> Receipt {
        let mut value = receipt();
        mutate(&mut value);
        value
    }

    #[test]
    fn a_receipt_names_one_checked_commit_and_its_bounded_paths() {
        assert!(receipt().valid());
        for value in [
            invalid(|r| r.step_id = "a/b".into()),
            invalid(|r| r.project_id = "api".into()),
            invalid(|r| {
                let commit = r.commit.clone();
                r.base_commit = commit;
            }),
            invalid(|r| r.commit = "not-a-commit".into()),
            invalid(|r| r.paths.clear()),
            invalid(|r| r.paths = vec!["../escape".into()]),
            invalid(|r| r.paths = vec!["C:\\tmp".into()]),
            invalid(|r| r.paths = vec!["a".repeat(MAX_PATH_BYTES + 1)]),
            invalid(|r| r.paths = (0..=MAX_PATHS).map(|i| format!("src/{i}")).collect()),
            invalid(|r| r.check.checked_commit = "d".repeat(40)),
            invalid(|r| r.check.exit_code = 1),
            invalid(|r| r.check.output_sha256 = "not-a-digest".into()),
            invalid(|r| r.check.script = "../outside.sh".into()),
        ] {
            assert!(!value.valid(), "{value:?}");
        }
    }

    #[test]
    fn stored_receipts_reject_unknown_fields_and_over_budget_lists() {
        let raw = serde_json::to_string(&vec![receipt()]).unwrap();
        assert_eq!(decode(&raw).unwrap().len(), 1);
        assert!(decode("[]").unwrap().is_empty());
        assert!(decode("[{}]").is_err());
        let unknown = raw.replace("\"commit\"", "\"extra\":1,\"commit\"");
        assert!(decode(&unknown).is_err());
        let over = serde_json::to_string(&vec![receipt(); 9]).unwrap();
        assert!(decode(&over).is_err());
    }

    #[test]
    fn freeze_steps_stay_in_plan_order() {
        let modes: OrchestrationModes = serde_json::from_value(serde_json::json!({
            "seq": {"builder": {"agent_id":"pi","model":null,"options":{}}, "steps": [
                {"kind":"todo","id":"one","title":"Read"},
                {"kind":"verify","id":"v","title":"Verify","depends_on":["one"],
                 "agent":{"agent_id":"pi","model":null,"options":{}}}
            ]},
            "dag": {"steps": [
                {"kind":"work_slice","id":"a","title":"API",
                 "project_id":"33333333-3333-4333-8333-333333333333",
                 "depends_on":[],"agent":{"agent_id":"pi","model":null,"options":{}}},
                {"kind":"verify","id":"v","title":"Verify","depends_on":["a"],
                 "agent":{"agent_id":"pi","model":null,"options":{}}}
            ]},
            "max": {"steps": [
                {"kind":"contract_freeze","id":"schema","title":"Freeze schema",
                 "project_id":"33333333-3333-4333-8333-333333333333",
                 "depends_on":[],"agent":{"agent_id":"pi","model":null,"options":{}},
                 "summary":"Publish the schema"},
                {"kind":"work_slice","id":"a","title":"API",
                 "project_id":"33333333-3333-4333-8333-333333333333",
                 "depends_on":["schema"],"agent":{"agent_id":"pi","model":null,"options":{}}},
                {"kind":"verify","id":"v","title":"Verify","depends_on":["schema","a"],
                 "agent":{"agent_id":"pi","model":null,"options":{}}}
            ]}
        }))
        .unwrap();
        assert_eq!(
            freeze_steps(&modes, OrchestrationMode::Max),
            vec![("schema", "33333333-3333-4333-8333-333333333333")]
        );
        assert!(freeze_steps(&modes, OrchestrationMode::Dag).is_empty());
    }

    fn repository() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::Builder::new()
            .prefix("contract-freeze-")
            .tempdir()
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        for args in [
            vec!["init", "-q", "--initial-branch=main"],
            vec!["config", "user.name", "Fixture"],
            vec!["config", "user.email", "fixture@example.invalid"],
        ] {
            command(&root, &args);
        }
        std::fs::write(root.join("base.txt"), "base\n").unwrap();
        command(&root, &["add", "base.txt"]);
        command(&root, &["commit", "-q", "-m", "base"]);
        (dir, root)
    }

    fn command(root: &Path, args: &[&str]) -> String {
        use std::{ffi::OsStr, process::Command};
        let out = Command::new("git")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("LC_ALL", "C")
            .current_dir(root)
            .args(args.iter().map(OsStr::new))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim_end().to_owned()
    }

    #[tokio::test]
    async fn the_receipt_commit_stays_the_first_commit_after_its_base() {
        let (_dir, root) = repository();
        let base = command(&root, &["rev-parse", "HEAD"]);
        let (_keep, stop) = tokio::sync::watch::channel(false);
        assert_eq!(
            first_commit(&root, &base, &base, &stop).await.unwrap(),
            None
        );
        std::fs::write(root.join("contract.txt"), "schema\n").unwrap();
        command(&root, &["add", "contract.txt"]);
        command(&root, &["commit", "-q", "-m", "freeze"]);
        let freeze = command(&root, &["rev-parse", "HEAD"]);
        assert_eq!(
            first_commit(&root, &base, &freeze, &stop).await.unwrap(),
            Some(freeze.clone())
        );
        // A later integrated commit never moves the freeze floor.
        std::fs::write(root.join("work.txt"), "work\n").unwrap();
        command(&root, &["add", "work.txt"]);
        command(&root, &["commit", "-q", "-m", "work"]);
        let tip = command(&root, &["rev-parse", "HEAD"]);
        assert_eq!(
            first_commit(&root, &base, &tip, &stop).await.unwrap(),
            Some(freeze)
        );
    }
}
