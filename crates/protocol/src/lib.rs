//! Types shared by Sakti processes at the wire boundary.

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u16 = 1;
pub const HEALTH_PATH: &str = "/v1/health";
pub const DEFAULT_HOST_ADDR: &str = "127.0.0.1:47735";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostStatus {
    Ok,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResponse {
    pub protocol_version: u16,
    pub status: HostStatus,
}

impl HealthResponse {
    pub const fn ready() -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            status: HostStatus::Ok,
        }
    }
}

mod plan;

pub use plan::{
    PLAN_PATH, PLAN_TURNS_PATH, PlanHttpError, PlanHttpErrorCode, PlanSnapshot, PlanTurn,
    PlanTurnErrorCode, PlanTurnStatus, SubmitPlanTurn,
};
