//! Shared wire contracts for parallel implementation.

use crate::{AgentSelection, PlanTurnErrorCode};
use serde::{Deserialize, Serialize};

/// Base route for MISSION_PROPOSALS_PATH.
pub const MISSION_PROPOSALS_PATH: &str = "/v1/mission-proposals";

/// Base route for MISSIONS_PATH.
pub const MISSIONS_PATH: &str = "/v1/missions";

/// Wire states for ProposalStatus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalStatus {
    /// Awaiting explicit approval.
    Draft,
    /// Frozen and linked to one Mission.
    Approved,
}

/// Wire states for MissionPhase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionPhase {
    /// Set up a Project before regular delivery Missions.
    Onboarding,
    /// Leader and user clarify the technical specification.
    Specify,
    /// Explicit Build approval has authorized worktree preparation.
    Build,
    /// A fresh adversarial review is evaluating the pinned result.
    Verify,
    /// A passing result awaits human review and confirmed merge.
    InReview,
    /// All required Project merges are confirmed.
    Done,
}

/// Wire states for LeaderAttemptStatus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaderAttemptStatus {
    /// Durable attempt awaiting dispatch.
    Queued,
    /// An actual harness attempt is running.
    Running,
    /// Attempt finished successfully.
    Completed,
    /// Attempt failed and may be retried explicitly.
    Failed,
    /// Host stopped before the attempt finished.
    Interrupted,
}

/// Wire representation of ProposalProject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalProject {
    /// Registered Project UUID.
    pub project_id: String,
    /// Saved Project name.
    pub name: String,
    /// Full local refs/heads/... ref.
    pub base_branch: String,
    /// Host-resolved full commit object ID.
    pub base_commit: String,
}

/// Wire representation of ProposalProjectInput.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalProjectInput {
    /// Registered Project UUID.
    pub project_id: String,
    /// Full local branch ref, never a command.
    pub base_branch: String,
}

/// Wire representation of MissionBrief.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionBrief {
    /// Short Mission label.
    pub title: String,
    /// User-visible outcome.
    pub objective: String,
    /// Constraints passed to the Leader.
    pub constraints: Vec<String>,
    /// Nonempty shared acceptance checks.
    pub acceptance_criteria: Vec<String>,
    /// Completed evidence references; empty is valid.
    pub exploration_ids: Vec<String>,
    /// Completed Captain Explore Workers attached to this proposal.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub explore_worker_ids: Vec<String>,
}

/// Wire representation of ProposalInput.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalInput {
    /// Draft brief, not approval of a technical specification.
    pub brief: MissionBrief,
    /// One to eight distinct Projects.
    pub projects: Vec<ProposalProjectInput>,
    /// Explicit override or null to resolve default on approval.
    pub leader_selection: Option<AgentSelection>,
}

/// Wire representation of CreateMissionProposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateMissionProposal {
    /// Idempotent operation UUID.
    pub request_id: String,
    /// Originating completed Plan turn UUID.
    pub origin_request_id: String,
    /// Validated structured proposal input.
    pub input: ProposalInput,
}

/// Wire representation of ReviseMissionProposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviseMissionProposal {
    /// Idempotent operation UUID.
    pub request_id: String,
    /// Current reviewed revision.
    pub expected_revision: u32,
    /// Complete replacement draft content.
    pub input: ProposalInput,
}

/// Wire representation of MissionProposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionProposal {
    /// Host-issued stable UUID.
    pub proposal_id: String,
    /// Originating Plan turn.
    pub origin_request_id: String,
    /// Positive safe integer revision.
    pub revision: u32,
    /// Approval state.
    pub status: ProposalStatus,
    /// Current proposed outcome and evidence.
    pub brief: MissionBrief,
    /// Host-resolved base snapshots.
    pub projects: Vec<ProposalProject>,
    /// Override shown in the proposal, if any.
    pub leader_selection: Option<AgentSelection>,
    /// Null until approved.
    pub mission_id: Option<String>,
}

/// Wire representation of MissionProposals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionProposals {
    /// Results in creation order.
    pub proposals: Vec<MissionProposal>,
    /// Opaque pagination cursor or null.
    pub next_cursor: Option<String>,
}

/// Wire representation of LeaderAttempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaderAttempt {
    /// Host-issued UUID; one durable dispatch identity.
    pub attempt_id: String,
    /// Attempt lifecycle.
    pub status: LeaderAttemptStatus,
    /// Durable visible partial reply.
    pub assistant_text: String,
    /// Existing harness error vocabulary; null for queued/running/completed.
    pub error_code: Option<PlanTurnErrorCode>,
}

/// Wire representation of Mission.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mission {
    /// Host-issued stable UUID.
    pub mission_id: String,
    /// Shared Specify conversation UUID.
    pub conversation_id: String,
    /// Approved proposal identity.
    pub proposal_id: String,
    /// Exact revision approved.
    pub proposal_revision: u32,
    /// Starts in Specify.
    pub phase: MissionPhase,
    /// Immutable initial approved brief.
    pub brief: MissionBrief,
    /// Approved membership and base commits.
    pub projects: Vec<ProposalProject>,
    /// Resolved immutable configuration for the initial Leader.
    pub leader_selection: AgentSelection,
    /// Current first-turn or retry attempt.
    pub leader_attempt: LeaderAttempt,
}

/// Project setup Mission, independent of proposal approval and delivery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OnboardingMission {
    pub mission_id: String,
    pub workflow: OnboardingWorkflow,
    pub phase: MissionPhase,
    pub title: String,
    pub project: MissionCardProject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OnboardingWorkflow {
    Onboarding,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MissionDetail {
    Delivery(Box<Mission>),
    Onboarding(OnboardingMission),
}

/// Wire representation of Missions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Missions {
    /// Delivery and Onboarding Missions, ordered within each workflow.
    pub missions: Vec<MissionDetail>,
    /// Opaque pagination cursor or null.
    pub next_cursor: Option<String>,
}

/// Compact projection returned by `GET /v1/missions?view=board`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionBoard {
    pub cards: Vec<MissionCard>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionCard {
    pub mission_id: String,
    pub title: String,
    pub projects: Vec<MissionCardProject>,
    pub phase: MissionPhase,
    pub column: MissionColumn,
    pub status: MissionCardStatus,
    pub needs_attention: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionCardProject {
    pub project_id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionColumn {
    Todo,
    InProgress,
    InReview,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionCardStatus {
    Onboarding,
    AwaitingOnboardingApproval,
    Specifying,
    AwaitingSpecApproval,
    ReadyToBuild,
    Building,
    Verifying,
    AwaitingPermission,
    ResumeRequired,
    ReadyToMerge,
    Merging,
    MergeConflict,
    Blocked,
    Done,
}

/// Wire representation of ApproveMissionProposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApproveMissionProposal {
    /// Exact reviewed revision.
    pub revision: u32,
    /// Displayed effective selection; Host revalidates and snapshots it.
    pub leader_selection: AgentSelection,
}

/// Wire representation of ApprovalResult.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalResult {
    /// Approved proposal.
    pub proposal: MissionProposal,
    /// Same Mission on duplicate approval.
    pub mission: Mission,
}

/// Wire representation of RetryMissionLeader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetryMissionLeader {
    /// Idempotent retry operation UUID.
    pub request_id: String,
    /// Terminal attempt being replaced; prevents duplicate retry.
    pub expected_attempt_id: String,
}

/// Wire representation of ChangedProposalProject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedProposalProject {
    /// Project whose base changed.
    pub project_id: String,
    /// Previously reviewed object ID.
    pub expected_commit: String,
    /// Current object ID, or null if ref is gone.
    pub current_commit: Option<String>,
}

/// Wire representation of ProposalConflict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalConflict {
    /// Conflict discriminator.
    pub code: ProposalConflictCode,
    /// Current unchanged proposal.
    pub proposal: MissionProposal,
    /// Only populated for base_changed.
    pub changed_projects: Vec<ChangedProposalProject>,
}

/// Wire states for ProposalConflictCode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalConflictCode {
    /// Proposal changed since review.
    StaleRevision,
    /// A base ref moved or disappeared.
    BaseChanged,
    /// An approved proposal cannot be revised.
    ProposalApproved,
}
