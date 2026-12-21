use crate::{AgentSelection, TurnActivity};
use serde::{Deserialize, Serialize};

pub const PLAN_PATH: &str = "/v1/plan";
pub const PLAN_TURNS_PATH: &str = "/v1/plan/turns";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanSnapshot {
    pub turns: Vec<PlanTurn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<PlanModels>,
}

/// Settings the Host would use for the next Plan turn without an explicit override.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanModels {
    pub scoped: AgentSelection,
    pub unscoped: AgentSelection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanProject {
    pub project_id: String,
    pub name: String,
    pub commit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanTurn {
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_operation_id: Option<String>,
    pub status: PlanTurnStatus,
    pub user_text: String,
    pub assistant_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<TurnActivity>,
    pub error_code: Option<PlanTurnErrorCode>,
    #[serde(default)]
    pub project_scope: Vec<PlanProject>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_project_id: Option<String>,
    /// ID of the linked Exploration, or null when no record is linked.
    /// Older Host responses may omit this field.
    #[serde(default)]
    pub exploration_id: Option<String>,
    /// Explicit selection supplied by the submitter, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_selection: Option<AgentSelection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmitPlanTurn {
    pub request_id: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub project_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_selection: Option<AgentSelection>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanTurnStatus {
    Running,
    Completed,
    Failed,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanTurnErrorCode {
    IndexUnavailable,
    HarnessUnavailable,
    HarnessAuthRequired,
    HarnessFailed,
    HarnessTimeout,
    ReplyTooLarge,
    HostInterrupted,
    ProjectUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanHttpErrorCode {
    InvalidRequest,
    RequestTooLarge,
    RequestIdConflict,
    TurnInProgress,
    StoreUnavailable,
    UnknownProject,
    AgentSelectionUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanHttpError {
    pub code: PlanHttpErrorCode,
}
