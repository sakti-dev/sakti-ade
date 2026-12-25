//! A seal includes Host ownership, current receipts, accepted graphs, specification,
//! target and Mission tips, prior merge proof and the exact bounded attachments.
use std::{
    fs::{File, OpenOptions},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    time::Duration,
};

use sakti_mission_diff::{ChangeContent, ChangeKind, Limits, WorktreeIdentity, read_diff};
use sakti_protocol::{BuildWorktree, WorktreePreparationStatus};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::watch;

use super::{
    review,
    store::{Member, Snapshot},
    uuid,
};
use crate::{
    builds::{git as repo, prepare},
    lifecycle_contract::{ReviewInput, ReviewedProject},
};

#[derive(Debug)]
pub(super) struct Blocked {
    pub code: &'static str,
    pub project: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct Attachment {
    pub(crate) project_id: String,
    mission_ref: String,
    mission_commit: String,
    target_ref: String,
    pub(super) target_commit: String,
    pub(super) comparison_base: String,
    pub(super) changes: Vec<Change>,
}

#[derive(Serialize)]
pub(super) struct Change {
    pub(super) path: String,
    pub(super) kind: &'static str,
    pub(super) patch: String,
}

pub(super) struct Pins {
    pub input: ReviewInput,
    pub evidence: Vec<Attachment>,
    pub seal: String,
}

const UNAVAILABLE: &str = "worktree_unavailable";
const MOVED: &str = "worktree_changed";
const INCOMPLETE: &str = "evidence_incomplete";

async fn attachment(
    identity: WorktreeIdentity,
    pin: &ReviewedProject,
) -> Result<Attachment, &'static str> {
    let mission_ref = identity.expected_ref.clone();
    let comparison_base = identity.build_base_commit.clone();
    let diff = tokio::task::spawn_blocking(move || {
        read_diff(
            &identity,
            Limits {
                max_entries: 256,
                max_patch_bytes_per_file: 32 * 1024,
                max_total_patch_bytes: 96 * 1024,
                timeout: Duration::from_secs(10),
            },
        )
    })
    .await
    .map_err(|_| UNAVAILABLE)?
    .map_err(|_| UNAVAILABLE)?;
    if diff.head_commit != pin.mission_commit || diff.base_commit != comparison_base {
        return Err(MOVED);
    }
    if [&diff.staged, &diff.unstaged, &diff.untracked]
        .iter()
        .any(|c| c.incomplete || !c.entries.is_empty())
    {
        return Err("worktree_dirty");
    }
    if diff.integrated.incomplete {
        return Err(INCOMPLETE);
    }
    let mut changes = Vec::new();
    for file in diff.integrated.entries {
        let ChangeContent::Text {
            patch,
            truncated: false,
        } = file.content
        else {
            return Err(INCOMPLETE);
        };
        let path = file.path.to_str().ok_or(INCOMPLETE)?;
        let kind = match file.kind {
            ChangeKind::Added => "added",
            ChangeKind::Deleted => "deleted",
            ChangeKind::Modified => "modified",
            ChangeKind::TypeChanged => "type_changed",
            _ => return Err(INCOMPLETE),
        };
        if path.is_empty()
            || file.path.is_absolute()
            || path.chars().any(char::is_control)
            || path.split('/').any(|s| {
                matches!(s, ".." | ".git" | ".ssh" | ".aws")
                    || s.starts_with(".env")
                    || s.ends_with(".pem")
                    || s.ends_with(".key")
            })
            || patch.is_empty()
            || !review::evidence_safe(&patch)
        {
            return Err(INCOMPLETE);
        }
        changes.push(Change {
            path: path.into(),
            kind,
            patch,
        });
    }
    Ok(Attachment {
        project_id: pin.project_id.clone(),
        mission_ref,
        mission_commit: pin.mission_commit.clone(),
        target_ref: pin.target_branch.clone(),
        target_commit: pin.target_commit.clone(),
        comparison_base,
        changes,
    })
}

/// The object-only diff between the pinned target tip and the exact reviewed
/// candidate, rendered from Git's object storage. Nothing here reads the
/// Mission worktree, so target-only files appear as retained content rather
/// than phantom deletions. Git rejections (drivers, filters, protocols) were
/// already checked on this repository before the combination.
async fn object_attachment(
    repo: &Path,
    pin: &ReviewedProject,
    target: &str,
    candidate: &str,
    stop: &watch::Receiver<bool>,
) -> Result<Attachment, &'static str> {
    let args = [
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-renames",
        "--no-relative",
        "--no-color",
        "--ignore-submodules=dirty",
        "--submodule=short",
        "-z",
        "--patch-with-raw",
        target,
        candidate,
        "--",
    ];
    let raw = String::from_utf8(
        repo::run(repo, &args, stop)
            .await
            .map_err(|_| UNAVAILABLE)?,
    )
    .map_err(|_| INCOMPLETE)?;
    let mut changes = Vec::new();
    if !raw.is_empty() {
        let (records, patch_stream) = raw.split_once("\0\0").ok_or(UNAVAILABLE)?;
        let mut fields = records.split('\0');
        let mut patches = patch_stream
            .strip_prefix("diff --git ")
            .ok_or(UNAVAILABLE)?
            .split("\ndiff --git ");
        while let Some(record) = fields.next() {
            let path = fields.next().ok_or(UNAVAILABLE)?;
            let section = patches.next().ok_or(UNAVAILABLE)?;
            let (_, status) = record.rsplit_once(' ').ok_or(UNAVAILABLE)?;
            let kind = match status {
                "A" => "added",
                "D" => "deleted",
                "M" => "modified",
                "T" => "type_changed",
                _ => return Err(INCOMPLETE),
            };
            let patch = format!("diff --git {section}");
            if changes.len() == 256
                || patch.len() > 32 * 1024
                || path.is_empty()
                || path.starts_with('/')
                || path.chars().any(char::is_control)
                || path.split('/').any(|s| {
                    matches!(s, ".." | ".git" | ".ssh" | ".aws")
                        || s.starts_with(".env")
                        || s.ends_with(".pem")
                        || s.ends_with(".key")
                })
                || !review::evidence_safe(&patch)
            {
                return Err(INCOMPLETE);
            }
            changes.push(Change {
                path: path.to_owned(),
                kind,
                patch,
            });
        }
        if patches.next().is_some() {
            return Err(UNAVAILABLE);
        }
    }
    Ok(Attachment {
        project_id: pin.project_id.clone(),
        mission_ref: pin.target_branch.clone(),
        mission_commit: candidate.to_owned(),
        target_ref: pin.target_branch.clone(),
        target_commit: target.to_owned(),
        comparison_base: target.to_owned(),
        changes,
    })
}

// No pending operation may be mistaken for a clean, committed Build, even
// when it happens to leave the index and worktree byte-identical to HEAD.
async fn idle(
    tree: &Path,
    loc: &repo::Location,
    member: &Member,
    stop: &watch::Receiver<bool>,
) -> Result<(), &'static str> {
    let admin = std::path::PathBuf::from(
        repo::text(tree, &["rev-parse", "--absolute-git-dir"], stop)
            .await
            .map_err(|_| MOVED)?,
    );
    if repo::exact(&admin).is_err()
        || admin.parent() != Some(loc.common.join("worktrees").as_path())
    {
        return Err(MOVED);
    }
    let missing =
        |p| std::fs::symlink_metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    for name in [
        "HEAD.lock",
        "index.lock",
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
        "sequencer",
        "BISECT_START",
    ] {
        if !missing(admin.join(name)) {
            return Err("write_pending");
        }
    }
    for name in [
        format!("refs/heads/{}.lock", member.branch),
        format!("{}.lock", member.target),
        "packed-refs.lock".into(),
    ] {
        if !missing(loc.common.join(name)) {
            return Err("write_pending");
        }
    }
    Ok(())
}

fn worktree(member: &Member) -> BuildWorktree {
    BuildWorktree {
        project_id: member.id.clone(),
        base_branch: member.target.clone(),
        base_commit: member.head.clone(),
        branch: member.branch.clone(),
        path: Some(member.path.clone()),
        status: WorktreePreparationStatus::Ready,
        error_code: None,
    }
}

async fn observe(
    root: &Path,
    mission: &str,
    member: &Member,
    stop: &watch::Receiver<bool>,
) -> Result<(ReviewedProject, Vec<Attachment>), &'static str> {
    let loc: repo::Location = serde_json::from_str(&member.location).map_err(|_| UNAVAILABLE)?;
    let tree = root
        .join("missions")
        .join(mission)
        .join("worktrees")
        .join(&member.id);
    if tree.to_str() != Some(member.path.as_str())
        || root.starts_with(&loc.root)
        || root.starts_with(&loc.common)
        || loc.root.starts_with(&tree)
        || repo::location(loc.root.clone(), stop)
            .await
            .map_err(|_| UNAVAILABLE)?
            != loc
    {
        return Err(UNAVAILABLE);
    }
    // v9's registration check compares HEAD with this field. Use the proven
    // last integration commit here, not the initial pre-Worker base.
    let work = worktree(member);
    prepare::verify_identity(&loc, &tree, &work, &member.directory, stop)
        .await
        .map_err(|_| UNAVAILABLE)?;
    if !prepare::registration(&loc, &tree, &work, stop)
        .await
        .map_err(|_| MOVED)?
    {
        return Err(MOVED);
    }
    repo::no_filters(&tree, stop)
        .await
        .map_err(|_| UNAVAILABLE)?;
    idle(&tree, &loc, member, stop).await?;
    let tip = repo::tip(&loc.root, &member.target, stop)
        .await
        .map_err(|_| MOVED)?;
    if let Some(merged) = &member.merged {
        repo::run(
            &loc.root,
            &["merge-base", "--is-ancestor", merged, &tip],
            stop,
        )
        .await
        .map_err(|_| "merge_proof_changed")?;
    }
    let mut pin = ReviewedProject {
        project_id: member.id.clone(),
        mission_commit: member.head.clone(),
        target_branch: member.target.clone(),
        target_commit: tip.clone(),
        merged_commit: member.merged.clone(),
        merge_candidate: None,
    };
    let (dev, ino) = member.directory.split_once(':').ok_or(UNAVAILABLE)?;
    let mut identity = WorktreeIdentity {
        canonical_root: tree.clone(),
        canonical_common_dir: loc.common.clone(),
        device: dev.parse().map_err(|_| UNAVAILABLE)?,
        inode: ino.parse().map_err(|_| UNAVAILABLE)?,
        expected_ref: format!("refs/heads/{}", member.branch),
        build_base_commit: member.base.clone(),
    };
    let mut evidence = vec![attachment(identity.clone(), &pin).await?];
    // The combination reads only object storage; no ref, index or worktree is
    // touched. Configured merge/diff drivers are rejected first. Only a real
    // combination commit is pinned for Merge to recompute: a fast-forward
    // equal to the reviewed Mission commit stays None, and a conflicting
    // combination is left to Merge's established conflict evidence and repair
    // recovery instead of stranding the review before any operation exists.
    let candidate = match repo::combined_commit(&loc.root, &tip, &member.head, stop).await {
        Ok(repo::Combined::Ready(oid)) => Some(oid),
        Ok(repo::Combined::Conflict { .. }) => None,
        Err(_) => return Err(UNAVAILABLE),
    };
    pin.merge_candidate = candidate
        .as_deref()
        .filter(|oid| *oid != member.head)
        .map(str::to_owned);
    // Never silently reuse a base-only diff after someone advances the target,
    // and never render a live Mission-worktree diff for a diverged target:
    // that would label target-only files as deleted even though the exact
    // reviewed candidate retains them. When the target carries changes that
    // the Mission does not (a real combination or a fast-forward to the
    // target tip), the second attachment is an object-only diff between the
    // pinned target tip and the exact candidate, so the reviewer sees precisely
    // the content Merge would deliver. A conflicting combination contributes
    // no second attachment: Merge records its real conflict evidence and
    // parks the Project for repair before any delivery.
    if member.base != tip
        && member.head != tip
        && let Some(candidate_oid) = candidate.as_deref()
    {
        if candidate_oid == member.head {
            identity.build_base_commit = tip.clone();
            evidence.push(attachment(identity, &pin).await?);
        } else {
            evidence.push(object_attachment(&loc.root, &pin, &tip, candidate_oid, stop).await?);
        }
    }
    if repo::tip(&loc.root, &member.target, stop)
        .await
        .map_err(|_| MOVED)?
        != tip
        || repo::location(loc.root.clone(), stop)
            .await
            .map_err(|_| MOVED)?
            != loc
        || repo::stamp(&tree).map_err(|_| MOVED)? != member.directory
    {
        return Err(MOVED);
    }
    Ok((pin, evidence))
}

pub(super) async fn inspect(
    root: &Path,
    s: &Snapshot,
    stop: &watch::Receiver<bool>,
) -> Result<Pins, Blocked> {
    let ledger = s.ledger.as_ref().ok_or(Blocked {
        code: "build_changed",
        project: None,
    })?;
    let mut input = ReviewInput {
        build: ledger.key.clone(),
        review_id: s.gate.review.clone().unwrap_or_else(uuid),
        round: s.gate.round,
        projects: Vec::new(),
    };
    let mut evidence = Vec::new();
    let mut budget = 112 * 1024usize;
    for member in &ledger.members {
        let error = |code| Blocked {
            code,
            project: Some(member.id.clone()),
        };
        let (pin, changes) = observe(root, &s.mission, member, stop)
            .await
            .map_err(error)?;
        let cost = serde_json::to_vec(&changes)
            .map_err(|_| error(INCOMPLETE))?
            .len();
        budget = budget.checked_sub(cost).ok_or_else(|| error(INCOMPLETE))?;
        input.projects.push(pin);
        evidence.extend(changes);
    }
    // Re-bracket the complete set after the last (possibly slow) attachment.
    for (member, pin) in ledger.members.iter().zip(&input.projects) {
        let error = |code| Blocked {
            code,
            project: Some(member.id.clone()),
        };
        let loc: repo::Location =
            serde_json::from_str(&member.location).map_err(|_| error(MOVED))?;
        let tree = Path::new(&member.path);
        let work = worktree(member);
        if repo::location(loc.root.clone(), stop)
            .await
            .map_err(|_| error(MOVED))?
            != loc
            || repo::tip(&loc.root, &member.target, stop)
                .await
                .map_err(|_| error(MOVED))?
                != pin.target_commit
        {
            return Err(error(MOVED));
        }
        prepare::verify(&loc, tree, &work, &member.directory, stop)
            .await
            .map_err(|_| error(MOVED))?;
        idle(tree, &loc, member, stop).await.map_err(error)?;
    }
    let error = || Blocked {
        code: INCOMPLETE,
        project: None,
    };
    if serde_json::to_vec(&(&input, &ledger.spec, &evidence))
        .map_err(|_| error())?
        .len()
        > 124 * 1024
    {
        return Err(error());
    }
    // A seal is intentionally independent of the retry/run/review UUIDs.
    let raw = serde_json::to_vec(&(ledger, input.round, &input.projects, &evidence))
        .map_err(|_| error())?;
    Ok(Pins {
        input,
        evidence,
        seal: format!("{:x}", Sha256::digest(raw)),
    })
}

const FILE_UNAVAILABLE: &str = "review_file_unavailable";
const FILE_INVALID: &str = "review_file_invalid_text";
const FILE_LIMIT: usize = 16 * 1024;

/// The registration's private common_id is the device:inode stamp of the
/// object store. Compare it to the open handle, not just its current pathname.
#[derive(Deserialize)]
struct ObjectStore {
    common_id: String,
}

pub(super) struct ReviewObjects {
    pub dir: PathBuf,
    location: repo::Location,
    _handle: File,
}

impl ReviewObjects {
    pub(super) async fn open(
        member: &Member,
        pin: &ReviewedProject,
        stop: &watch::Receiver<bool>,
    ) -> Result<Self, &'static str> {
        let commit = pin.read_commit().to_owned();
        let search = std::env::var_os("PATH").ok_or(FILE_UNAVAILABLE)?;
        if member.id != pin.project_id
            || !repo::oid(&commit)
            || commit.len() != pin.target_commit.len()
            || (pin.merge_candidate.is_none() && member.head != commit)
            || std::env::split_paths(&search).any(|dir| !dir.is_absolute())
        {
            return Err(FILE_UNAVAILABLE);
        }
        let loc: repo::Location =
            serde_json::from_str(&member.location).map_err(|_| FILE_UNAVAILABLE)?;
        let store: ObjectStore =
            serde_json::from_str(&member.location).map_err(|_| FILE_UNAVAILABLE)?;
        let common = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&loc.common)
            .map_err(|_| FILE_UNAVAILABLE)?;
        let meta = common.metadata().map_err(|_| FILE_UNAVAILABLE)?;
        let dir = PathBuf::from(format!(
            "/proc/{}/fd/{}",
            std::process::id(),
            common.as_raw_fd()
        ));
        if store.common_id != format!("{}:{}", meta.dev(), meta.ino())
            || repo::location(loc.root.clone(), stop)
                .await
                .map_err(|_| FILE_UNAVAILABLE)?
                != loc
            || repo::exact(&loc.common.join("objects")).is_err()
            || !std::fs::symlink_metadata(dir.join("objects/info/alternates"))
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Err(FILE_UNAVAILABLE);
        }
        Ok(Self {
            dir,
            location: loc,
            _handle: common,
        })
    }

    pub(super) async fn confirm(&self, stop: &watch::Receiver<bool>) -> Result<(), &'static str> {
        if self.dir.canonicalize().map_err(|_| FILE_UNAVAILABLE)? != self.location.common
            || repo::location(self.location.root.clone(), stop)
                .await
                .map_err(|_| FILE_UNAVAILABLE)?
                != self.location
        {
            return Err(FILE_UNAVAILABLE);
        }
        Ok(())
    }
}

pub(super) async fn review_file(
    member: &Member,
    pin: &ReviewedProject,
    path: &str,
    stop: &watch::Receiver<bool>,
) -> Result<String, &'static str> {
    let source = ReviewObjects::open(member, pin, stop).await?;
    // Read the exact combined candidate Verify sealed, not just the Mission
    // commit: the reviewer must see what Merge would deliver.
    let text = literal_blob(&source.dir, pin.read_commit(), path, stop).await?;
    source.confirm(stop).await?;
    Ok(text)
}

pub(super) async fn literal_blob(
    dir: &Path,
    commit: &str,
    path: &str,
    stop: &watch::Receiver<bool>,
) -> Result<String, &'static str> {
    // Same literal, raw-object contract as Specify. The shared runner disables
    // replacements, external protocols, hooks, filters and lazy fetching.
    let kind = repo::text(
        dir,
        &["--git-dir=.", "--no-lazy-fetch", "cat-file", "-t", commit],
        stop,
    )
    .await
    .map_err(|_| FILE_UNAVAILABLE)?;
    if kind != "commit" {
        return Err(FILE_UNAVAILABLE);
    }
    let entry = repo::run(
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
    if fields.next().is_some() || oid.len() != commit.len() || !repo::oid(oid) {
        return Err(FILE_UNAVAILABLE);
    }
    if size > FILE_LIMIT {
        return Err("review_file_too_large");
    }
    // ls-tree infers the kind from the mode. Reject malformed entries that
    // would let cat-file peel a tag rather than return the exact object.
    if repo::text(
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
    let bytes = repo::run(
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
    if !review::evidence_safe(&text)
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(FILE_INVALID);
    }
    Ok(text)
}
