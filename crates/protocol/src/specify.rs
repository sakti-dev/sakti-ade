//! Interactive Specify and immutable specification wire contracts.
use crate::AgentSelection;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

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
    /// Structured work covered by this revision; omitted on legacy revisions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deliverables: Option<Vec<Deliverable>>,
}

/// One inspectable result in a saved specification revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deliverable {
    /// Stable ID unique within the saved revision.
    pub id: String,
    /// Short human-readable result title.
    pub title: String,
    /// Mission Project that owns the result.
    pub project_id: String,
    /// Deliverable IDs that must be satisfied first.
    #[serde(default)]
    pub requires: Vec<String>,
    /// Saved reviewable document IDs referenced by this result.
    #[serde(default)]
    pub reference_ids: Vec<String>,
}

/// Stable validation failure codes for deliverables and mode coverage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliverableValidationCode {
    /// A fresh submission has no deliverables.
    DeliverablesRequired,
    /// A fresh submission has too many deliverables.
    DeliverablesLimit,
    /// A submitted plan has no mode coverage.
    CoverageRequired,
    /// A Build step has no assigned deliverable.
    DeliverableUnassigned,
    /// A deliverable appears more than once in one mode.
    DeliverableDuplicateAssignment,
    /// A deliverable's Project does not own it for this step.
    DeliverableWrongProject,
    /// A prerequisite is not satisfied by earlier work in this mode.
    DeliverablePrerequisiteUnsatisfied,
    /// A deliverable ID has an invalid shape.
    DeliverableInvalidId,
    /// Two deliverables share one ID.
    DeliverableDuplicateId,
    /// A deliverable title is empty or too long.
    DeliverableInvalidTitle,
    /// A requires list is duplicated, too long, or self-referential.
    DeliverableInvalidRequires,
    /// A requires entry names no saved deliverable.
    DeliverableUnknownRequires,
    /// A reference list is duplicated or too long.
    DeliverableInvalidReference,
    /// A reference entry names no saved reviewable document.
    DeliverableUnknownReference,
    /// The requires graph is cyclic.
    DeliverableCycle,
    /// Coverage names a step that is not a Build step in this mode.
    CoverageUnknownStep,
    /// Coverage names a deliverable absent from the saved revision.
    CoverageUnknownDeliverable,
}

impl DeliverableValidationCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DeliverablesRequired => "deliverables_required",
            Self::DeliverablesLimit => "deliverables_limit",
            Self::CoverageRequired => "coverage_required",
            Self::DeliverableUnassigned => "deliverable_unassigned",
            Self::DeliverableDuplicateAssignment => "deliverable_duplicate_assignment",
            Self::DeliverableWrongProject => "deliverable_wrong_project",
            Self::DeliverablePrerequisiteUnsatisfied => "deliverable_prerequisite_unsatisfied",
            Self::DeliverableInvalidId => "deliverable_invalid_id",
            Self::DeliverableDuplicateId => "deliverable_duplicate_id",
            Self::DeliverableInvalidTitle => "deliverable_invalid_title",
            Self::DeliverableInvalidRequires => "deliverable_invalid_requires",
            Self::DeliverableUnknownRequires => "deliverable_unknown_requires",
            Self::DeliverableInvalidReference => "deliverable_invalid_reference",
            Self::DeliverableUnknownReference => "deliverable_unknown_reference",
            Self::DeliverableCycle => "deliverable_cycle",
            Self::CoverageUnknownStep => "coverage_unknown_step",
            Self::CoverageUnknownDeliverable => "coverage_unknown_deliverable",
        }
    }
}

/// Typed, deterministic failure returned by deliverable and coverage validation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliverableValidationError {
    /// Stable failure code.
    pub code: DeliverableValidationCode,
    /// Mode whose coverage failed, when the failure belongs to a mode.
    pub mode: Option<crate::OrchestrationMode>,
    /// Build step whose mapping failed, when known.
    pub step_id: Option<String>,
    /// Deliverable whose assignment or fields failed, when known.
    pub deliverable_id: Option<String>,
    /// Unsatisfied prerequisite ID, when the failure is a prerequisite.
    pub requires: Option<String>,
}

impl DeliverableValidationError {
    /// Start a failure with only a stable code set.
    pub fn new(code: DeliverableValidationCode) -> Self {
        Self {
            code,
            mode: None,
            step_id: None,
            deliverable_id: None,
            requires: None,
        }
    }

    pub(crate) fn mode(mut self, mode: crate::OrchestrationMode) -> Self {
        self.mode = Some(mode);
        self
    }

    pub(crate) fn step(mut self, step_id: &str) -> Self {
        self.step_id = Some(step_id.to_owned());
        self
    }

    pub(crate) fn deliverable(mut self, deliverable_id: &str) -> Self {
        self.deliverable_id = Some(deliverable_id.to_owned());
        self
    }

    pub(crate) fn requires(mut self, requires: &str) -> Self {
        self.requires = Some(requires.to_owned());
        self
    }
}

/// Validate a saved deliverable contract against Mission Projects and references.
pub fn validate_deliverables(
    deliverables: &[Deliverable],
    projects: &[String],
    references: &BTreeSet<String>,
) -> Result<(), DeliverableValidationError> {
    if deliverables.is_empty() {
        return Err(DeliverableValidationError::new(
            DeliverableValidationCode::DeliverablesRequired,
        ));
    }
    if deliverables.len() > 64 {
        return Err(DeliverableValidationError::new(
            DeliverableValidationCode::DeliverablesLimit,
        ));
    }

    let ids: BTreeSet<&str> = deliverables
        .iter()
        .map(|deliverable| deliverable.id.as_str())
        .collect();
    let mut seen = BTreeSet::new();
    for deliverable in deliverables {
        let id = deliverable.id.as_str();
        if !valid_id(id) {
            return Err(DeliverableValidationError::new(
                DeliverableValidationCode::DeliverableInvalidId,
            )
            .deliverable(id));
        }
        if !seen.insert(id) {
            return Err(DeliverableValidationError::new(
                DeliverableValidationCode::DeliverableDuplicateId,
            )
            .deliverable(id));
        }
        if deliverable.title.trim().is_empty() || deliverable.title.len() > 128 {
            return Err(DeliverableValidationError::new(
                DeliverableValidationCode::DeliverableInvalidTitle,
            )
            .deliverable(id));
        }
        if !projects
            .iter()
            .any(|project| project == &deliverable.project_id)
        {
            return Err(DeliverableValidationError::new(
                DeliverableValidationCode::DeliverableWrongProject,
            )
            .deliverable(id));
        }
        let requires: BTreeSet<&str> = deliverable.requires.iter().map(String::as_str).collect();
        if deliverable.requires.len() > 32
            || requires.len() != deliverable.requires.len()
            || requires.contains(id)
        {
            return Err(DeliverableValidationError::new(
                DeliverableValidationCode::DeliverableInvalidRequires,
            )
            .deliverable(id));
        }
        if let Some(missing) = requires.iter().find(|requires| !ids.contains(**requires)) {
            return Err(DeliverableValidationError::new(
                DeliverableValidationCode::DeliverableUnknownRequires,
            )
            .deliverable(id)
            .requires(missing));
        }
        let reference_ids: BTreeSet<&str> = deliverable
            .reference_ids
            .iter()
            .map(String::as_str)
            .collect();
        if deliverable.reference_ids.len() > 16
            || reference_ids.len() != deliverable.reference_ids.len()
        {
            return Err(DeliverableValidationError::new(
                DeliverableValidationCode::DeliverableInvalidReference,
            )
            .deliverable(id));
        }
        if let Some(missing) = reference_ids
            .iter()
            .find(|reference| !references.contains(**reference))
        {
            return Err(DeliverableValidationError::new(
                DeliverableValidationCode::DeliverableUnknownReference,
            )
            .deliverable(id)
            .requires(missing));
        }
    }

    if has_cycle(deliverables) {
        return Err(DeliverableValidationError::new(
            DeliverableValidationCode::DeliverableCycle,
        ));
    }
    Ok(())
}

fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn has_cycle(deliverables: &[Deliverable]) -> bool {
    let index: BTreeMap<&str, usize> = deliverables
        .iter()
        .enumerate()
        .map(|(index, deliverable)| (deliverable.id.as_str(), index))
        .collect();
    let mut indegree = vec![0usize; deliverables.len()];
    let mut dependents: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (dependent, deliverable) in deliverables.iter().enumerate() {
        for requires in &deliverable.requires {
            let Some(&prerequisite) = index.get(requires.as_str()) else {
                continue;
            };
            indegree[dependent] += 1;
            dependents.entry(prerequisite).or_default().push(dependent);
        }
    }
    let mut ready: VecDeque<usize> = indegree
        .iter()
        .enumerate()
        .filter_map(|(index, degree)| (*degree == 0).then_some(index))
        .collect();
    let mut visited = 0;
    while let Some(prerequisite) = ready.pop_front() {
        visited += 1;
        if let Some(next) = dependents.get(&prerequisite) {
            for &dependent in next {
                indegree[dependent] -= 1;
                if indegree[dependent] == 0 {
                    ready.push_back(dependent);
                }
            }
        }
    }
    visited != deliverables.len()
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
