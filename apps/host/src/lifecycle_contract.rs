//! Frozen types shared by the four Mission lifecycle handoffs.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildKey {
    pub mission_id: String,
    pub build_id: String,
    pub spec_revision: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttemptKey {
    pub build_id: String,
    pub slice_id: String,
    pub attempt_id: String,
    pub project_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompletedAttempt {
    pub key: AttemptKey,
    pub base_commit: String,
    pub result_commit: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IntegrationReceipt {
    pub key: AttemptKey,
    pub previous_mission_commit: String,
    pub mission_commit: String,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    AskForApproval,
    AcceptEdits,
    #[default]
    FullAccess,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkerState {
    Prepared,
    Starting,
    Running,
    WaitingPermission,
    Pausing,
    Paused,
    Completed,
    Failed,
    Interrupted,
    Cancelled,
    NeedsAttention,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Build,
    Verify,
    InReview,
    Done,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedProject {
    pub project_id: String,
    pub mission_commit: String,
    pub target_branch: String,
    pub target_commit: String,
    pub merged_commit: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewInput {
    pub build: BuildKey,
    pub review_id: String,
    pub round: u32,
    pub projects: Vec<ReviewedProject>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewFinding {
    pub project_id: String,
    pub summary: String,
    pub evidence: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "verdict", rename_all = "snake_case", deny_unknown_fields)]
pub enum ReviewVerdict {
    Passed { summary: String },
    Findings { findings: Vec<ReviewFinding> },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SliceDeclaration {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub objective: String,
    pub depends_on: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestId {
    pub request_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergeRequest {
    pub request_id: String,
    pub review_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhaseSnapshot {
    pub build: BuildKey,
    pub phase: Phase,
    pub round: u32,
    pub version: u64,
    pub resume_required: bool,
    pub review_id: Option<String>,
    pub blocker: Option<String>,
}
