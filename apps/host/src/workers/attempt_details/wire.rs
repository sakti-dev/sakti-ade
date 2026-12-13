//! Deliberately no raw journal, permission, command or session payloads.
use crate::lifecycle_contract::WorkerState;
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Source {
    Integration,
    Permission,
    Worker,
    Preparation,
}

#[derive(Serialize)]
pub(super) struct Blocker {
    pub slice_id: String,
    pub title: String,
    pub attempt_id: Option<String>,
    pub source: Source,
    pub code: &'static str,
}

#[derive(Serialize)]
pub(super) struct MissionBlockers {
    pub mission_id: String,
    pub build_id: Option<String>,
    pub blockers: Vec<Blocker>,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Preparation {
    Preparing,
    Prepared,
    NeedsAttention,
}

#[derive(Serialize)]
pub(super) struct AttemptSummary {
    pub attempt_id: String,
    pub preparation_state: Option<Preparation>,
    pub worker_state: Option<WorkerState>,
    pub error_code: Option<&'static str>,
    pub integrated: bool,
}

#[derive(Serialize)]
pub(super) struct SliceAttempts {
    pub mission_id: String,
    pub build_id: String,
    pub slice_id: String,
    pub current: Option<AttemptSummary>,
    pub previous: Vec<AttemptSummary>,
    pub next_cursor: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Dispatch {
    NotDispatched,
    Unknown,
    Dispatched,
}

#[derive(Serialize)]
pub(super) struct Run {
    pub generation: u64,
    pub dispatch: Dispatch,
    pub error_code: Option<&'static str>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Decision {
    Allow,
    Deny,
}

#[derive(Serialize)]
pub(super) struct Permission {
    pub decision: Option<Decision>,
}

#[derive(Serialize)]
pub(super) struct AttemptDetail {
    pub mission_id: String,
    pub build_id: String,
    pub slice_id: String,
    pub attempt: AttemptSummary,
    pub agent_id: Option<String>,
    pub model: Option<String>,
    pub latest_run: Option<Run>,
    pub latest_permission: Option<Permission>,
}
