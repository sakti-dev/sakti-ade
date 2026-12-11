use serde::{Deserialize, Serialize};

pub const PLAN_PATH: &str = "/v1/plan";
pub const PLAN_TURNS_PATH: &str = "/v1/plan/turns";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanSnapshot {
    pub turns: Vec<PlanTurn>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanTurn {
    pub request_id: String,
    pub status: PlanTurnStatus,
    pub user_text: String,
    pub assistant_text: String,
    pub error_code: Option<PlanTurnErrorCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmitPlanTurn {
    pub request_id: String,
    pub text: String,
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
    HarnessUnavailable,
    HarnessAuthRequired,
    HarnessFailed,
    HarnessTimeout,
    ReplyTooLarge,
    HostInterrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanHttpErrorCode {
    InvalidRequest,
    RequestTooLarge,
    RequestIdConflict,
    TurnInProgress,
    StoreUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanHttpError {
    pub code: PlanHttpErrorCode,
}
