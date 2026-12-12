//! Build authorization and recoverable worktree preparation wire contracts.
use crate::{ProposalProject, SpecificationRevision};
use serde::{Deserialize, Serialize};

/// Lifecycle values for BuildPreparationStatus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildPreparationStatus {
    /// Preparing worktree preparation state.
    Preparing,
    /// Ready worktree preparation state.
    Ready,
    /// Failed worktree preparation state.
    Failed,
    /// Interrupted worktree preparation state.
    Interrupted,
}

/// Lifecycle values for WorktreePreparationStatus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreePreparationStatus {
    /// Pending repository preparation state.
    Pending,
    /// Creating repository preparation state.
    Creating,
    /// Ready repository preparation state.
    Ready,
    /// Failed repository preparation state.
    Failed,
    /// NeedsAttention repository preparation state.
    NeedsAttention,
}

/// Lifecycle values for BuildPreparationError.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildPreparationError {
    /// ProjectUnavailable preparation failure.
    ProjectUnavailable,
    /// BaseChanged preparation failure.
    BaseChanged,
    /// BranchTaken preparation failure.
    BranchTaken,
    /// PathTaken preparation failure.
    PathTaken,
    /// GitFailed preparation failure.
    GitFailed,
    /// ProjectionFailed preparation failure.
    ProjectionFailed,
    /// HostInterrupted preparation failure.
    HostInterrupted,
    /// WorktreeChanged preparation failure.
    WorktreeChanged,
}

/// Wire representation of BuildPreview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildPreview {
    /// Mission UUID.
    pub mission_id: String,
    /// Exact currently approved/latest revision.
    pub specification: SpecificationRevision,
    /// Current Host-resolved bases shown before Build approval.
    pub projects: Vec<ProposalProject>,
}

/// Wire representation of ApproveBuild.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApproveBuild {
    /// Idempotent explicit Build approval UUID.
    pub request_id: String,
    /// Exact approved/latest revision from preview.
    pub specification_revision: u32,
    /// Exact displayed branch/commit snapshots; Host revalidates them.
    pub projects: Vec<ProposalProject>,
}

/// Wire representation of BuildWorktree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildWorktree {
    /// Approved Project UUID.
    pub project_id: String,
    /// Approved full local base ref.
    pub base_branch: String,
    /// Pinned approved commit.
    pub base_commit: String,
    /// Host-generated managed branch name.
    pub branch: String,
    /// Confirmed managed local path, null until registered.
    pub path: Option<String>,
    /// Repository preparation state.
    pub status: WorktreePreparationStatus,
    /// Null for nonfailure states.
    pub error_code: Option<BuildPreparationError>,
}

/// Wire representation of BuildPreparation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildPreparation {
    /// Stable Build authorization UUID.
    pub build_id: String,
    /// Mission UUID.
    pub mission_id: String,
    /// Immutable approved specification version.
    pub specification_revision: u32,
    /// Aggregate preparation state, not Worker execution.
    pub status: BuildPreparationStatus,
    /// One row per approved Project.
    pub projects: Vec<BuildWorktree>,
    /// Aggregate failure/interruption reason.
    pub error_code: Option<BuildPreparationError>,
}

/// Wire representation of RetryBuildPreparation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetryBuildPreparation {
    /// Idempotent retry UUID.
    pub request_id: String,
    /// Existing failed/interrupted preparation; never a new authorization.
    pub expected_build_id: String,
}

/// Wire representation of BuildConflict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildConflict {
    /// base_changed or build_approval_conflict.
    pub code: BuildConflictCode,
    /// Current preview requiring renewed user review.
    pub preview: BuildPreview,
}

/// Values for BuildConflictCode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuildConflictCode {
    /// BaseChanged state.
    BaseChanged,
    /// BuildApprovalConflict state.
    BuildApprovalConflict,
}
