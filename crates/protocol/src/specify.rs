//! Interactive Specify and immutable specification wire contracts.
use crate::AgentSelection;
use serde::{Deserialize, Serialize};

/// Lifecycle values for MissionTurnStatus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionTurnStatus {
    /// Queued execution state.
    Queued,
    /// Running execution state.
    Running,
    /// Completed execution state.
    Completed,
    /// Failed execution state.
    Failed,
    /// Interrupted execution state.
    Interrupted,
    /// Cancelled execution state.
    Cancelled,
}

/// Lifecycle values for MissionTurnOrigin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionTurnOrigin {
    /// Initial Leader turn created by Mission approval.
    Approval,
    /// Explicit user follow-up.
    Message,
}

/// Lifecycle values for MissionTurnError.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MissionTurnError {
    /// The project index could not be prepared before dispatch.
    IndexUnavailable,
    /// HarnessUnavailable failure reason.
    HarnessUnavailable,
    /// HarnessAuthRequired failure reason.
    HarnessAuthRequired,
    /// HarnessFailed failure reason.
    HarnessFailed,
    /// HarnessTimeout failure reason.
    HarnessTimeout,
    /// ReplyTooLarge failure reason.
    ReplyTooLarge,
    /// HostInterrupted failure reason.
    HostInterrupted,
    /// UserCancelled failure reason.
    UserCancelled,
    /// UnsupportedConfiguration failure reason.
    UnsupportedConfiguration,
    /// PolicyUnsupported failure reason.
    PolicyUnsupported,
}

/// Wire representation of MissionTurn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionTurn {
    /// Stable Host turn UUID.
    pub turn_id: String,
    /// Submission UUID, null for the initial approval-origin turn.
    pub request_id: Option<String>,
    /// Why this turn exists.
    pub origin: MissionTurnOrigin,
    /// Exact accepted user text, or approved objective for the initial turn.
    pub user_text: String,
    /// Visible text committed before publication.
    pub assistant_text: String,
    /// Public tool activity for this turn, when observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<crate::TurnActivity>,
    /// Current execution state.
    pub status: MissionTurnStatus,
    /// Null for queued/running/completed states.
    pub error_code: Option<MissionTurnError>,
    /// Immutable effective runtime settings for this turn.
    pub selection: AgentSelection,
}

/// Wire representation of MissionConversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionConversation {
    /// Mission UUID.
    pub mission_id: String,
    /// Same existing shared conversation identity.
    pub conversation_id: String,
    /// Phase permission for new human messages, independent of turn occupancy.
    #[serde(default)]
    pub can_message_leader: bool,
    /// Last accepted explicit turn selection, initially the approved Leader.
    pub default_selection: AgentSelection,
    /// Durable chronological turns, including the initial turn exactly once.
    pub turns: Vec<MissionTurn>,
}

/// Wire representation of SubmitMissionTurn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmitMissionTurn {
    /// Idempotent submission UUID.
    pub request_id: String,
    /// Exact message text.
    pub text: String,
    /// Null inherits the conversation default at first acceptance.
    pub selection: Option<AgentSelection>,
    /// Explicit request to diagnose and retry this Build's preparation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_build_id: Option<String>,
}

/// Wire representation of CancelMissionTurn.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CancelMissionTurn {
    /// Idempotent cancel operation UUID.
    pub request_id: String,
    /// Queued/running turn to cancel, never a newer one.
    pub expected_turn_id: String,
}

/// Wire representation of ProjectSpecification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSpecification {
    /// Approved Mission member UUID.
    pub project_id: String,
    /// Instructions relevant to this repository only.
    pub markdown: String,
}

/// Wire representation of SpecificationContent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecificationContent {
    /// Shared technical specification and acceptance checks.
    pub markdown: String,
    /// Repository-specific appendices; omitted members have no appendix.
    pub projects: Vec<ProjectSpecification>,
    /// Optional check approved with this revision for a single-Project Mission.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_check: Option<VerificationCheck>,
}

/// A repository-relative shell script reviewed with the specification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationCheck {
    pub script: String,
    #[serde(
        default,
        skip_serializing_if = "VerificationCheckSource::is_pinned_base"
    )]
    pub source: VerificationCheckSource,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationCheckSource {
    #[default]
    PinnedBase,
    MissionWorktree,
}

impl VerificationCheckSource {
    pub fn is_pinned_base(&self) -> bool {
        *self == Self::PinnedBase
    }
}

/// Exact source text captured for review with an immutable revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationCheckSnapshot {
    pub project_id: String,
    pub path: String,
    pub sha256: String,
    pub text: String,
}

impl VerificationCheck {
    /// Accept a literal, portable relative path with no traversal or shell syntax.
    pub fn is_valid(&self) -> bool {
        self.script.len() <= 256
            && self.script.split('/').all(|component| {
                !component.is_empty()
                    && !component.starts_with('.')
                    && component
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
            })
    }
}

/// Lifecycle values for SpecificationOrigin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecificationOrigin {
    /// Explicit editor save.
    User,
    /// Validated structured draft following a Leader reply.
    Leader,
}

/// Wire representation of SpecificationRevision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecificationRevision {
    /// Mission UUID.
    pub mission_id: String,
    /// Positive immutable revision number.
    pub revision: u32,
    /// Who prepared the revision.
    pub origin: SpecificationOrigin,
    /// Completed turn informing a Leader draft, otherwise null.
    pub source_turn_id: Option<String>,
    /// Immutable exact text and appendices.
    pub content: SpecificationContent,
}

/// Wire representation of MissionSpecification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MissionSpecification {
    /// Mission UUID.
    pub mission_id: String,
    /// Null before a draft exists.
    pub current: Option<SpecificationRevision>,
    /// Approved exact revision, null before approval; may be older than current.
    pub approved_revision: Option<u32>,
}

/// Wire representation of SaveSpecification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveSpecification {
    /// Idempotent editor save UUID.
    pub request_id: String,
    /// Zero for first revision, otherwise exact current revision.
    pub expected_revision: u32,
    /// Complete replacement draft, never an in-place mutation.
    pub content: SpecificationContent,
}

/// Wire representation of ApproveSpecification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApproveSpecification {
    /// Idempotent approval operation UUID.
    pub request_id: String,
    /// Exact current revision displayed to the user.
    pub revision: u32,
}

/// Wire representation of SpecificationConflict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecificationConflict {
    /// specification_conflict or specification_not_approved.
    pub code: SpecificationConflictCode,
    /// Current authoritative state for review.
    pub specification: MissionSpecification,
}

/// Values for SpecificationConflictCode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpecificationConflictCode {
    /// SpecificationConflict state.
    SpecificationConflict,
    /// SpecificationNotApproved state.
    SpecificationNotApproved,
}
