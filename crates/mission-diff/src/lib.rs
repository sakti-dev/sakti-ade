//! Read-only, synchronous Mission diff for Linux. The Host should call this
//! off its async executor with the verified Build ledger record, never paths
//! from an HTTP request. See [read_diff] for retry and observation semantics.

mod files;
mod git;
mod identity;
mod report;
mod worktree_files;

pub use worktree_files::{WorktreeFiles, read_worktree_files};

use std::{path::PathBuf, time::Duration};

/// A checkout's recorded canonical directories, root identity and pinned full
/// commit ID. Set `expected_ref` to its full branch ref, or `HEAD` for a
/// detached checkout at the pinned commit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorktreeIdentity {
    pub canonical_root: PathBuf,
    pub canonical_common_dir: PathBuf,
    pub device: u64,
    pub inode: u64,
    pub expected_ref: String,
    pub build_base_commit: String,
}

/// Entry and total patch budgets are shared in report order, not per section.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_entries: usize,
    pub max_patch_bytes_per_file: usize,
    pub max_total_patch_bytes: usize,
    pub timeout: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    TypeChanged,
    Unmerged,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileChange {
    /// Repository-relative Unix path. Do not round-trip via lossy text.
    pub path: PathBuf,
    pub kind: ChangeKind,
    pub content: ChangeContent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeContent {
    Text { patch: String, truncated: bool },
    Binary,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changes {
    pub entries: Vec<FileChange>,
    /// At least one entry may have been omitted, even if entries is empty.
    pub incomplete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MissionDiff {
    pub base_commit: String,
    pub head_commit: String,
    pub integrated: Changes,
    pub staged: Changes,
    pub unstaged: Changes,
    pub untracked: Changes,
}

/// Deliberately excludes process output, OS errors and absolute paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffError {
    InvalidInput,
    WorktreeUnavailable,
    BaseUnavailable,
    ChangedDuringRead,
    TimedOut,
    GitFailed,
}

impl std::fmt::Display for DiffError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for DiffError {}

/// Compare pinned base → captured HEAD → index → disk, then list untracked
/// files. Retry ChangedDuringRead. Reverify unavailable worktrees in the Host;
/// persistent incidents and one Leader wake per incident belong there, not
/// here. Reading never dispatches a Worker.
///
/// This is **not atomic**. Identity, HEAD, index stamp, local Git listings and
/// file observations bracket patch production. Regular files also get a byte
/// sample (up to 1 MiB each, 32 MiB shared per pass) in addition to nanosecond
/// metadata. Changes wholly between observations, outside bounded prefixes,
/// or after the last observation may escape detection. Requires local Linux
/// storage and procfs; deadlines cannot preempt a blocked kernel filesystem call.
///
/// Safety ceilings are 4 MiB of listing data per section, 8,192 returned files,
/// 1 MiB per patch and 16 MiB total patch text. Limits can reduce them to zero.
/// Lists and patches signal omissions independently; unsafe/special content
/// is unavailable. Git subprocesses share the deadline, plus bounded cleanup.
///
/// # Errors
/// Returns a typed error for invalid inputs, unavailable identities or bases,
/// observed changes, deadline expiry, or unsuccessful Git operations.
pub fn read_diff(identity: &WorktreeIdentity, limits: Limits) -> Result<MissionDiff, DiffError> {
    let git = git::Git {
        root: &identity.canonical_root,
        deadline: identity::deadline(identity, limits)?,
    };
    let before = identity::verify(&git, identity)?;
    let result = match report::Plan::capture(&git, &identity.build_base_commit, &before.head) {
        Ok(plan) => {
            let result = plan.render(&git, limits);
            git.check()?;
            plan.recheck(&git).and(result)
        }
        Err(error) => Err(error),
    };
    // Enumeration or patch generation may itself have failed because the
    // Mission moved. Prefer evidence of a change, not a generic Git failure.
    git.check()?;
    let after = identity::verify(&git, identity);
    match after {
        Ok(state) if state == before => (),
        Ok(_) | Err(DiffError::WorktreeUnavailable | DiffError::BaseUnavailable) => {
            return Err(DiffError::ChangedDuringRead);
        }
        Err(error) => return Err(error),
    }
    git.check()?;
    result
}
