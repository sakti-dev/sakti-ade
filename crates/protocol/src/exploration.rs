use serde::{Deserialize, Serialize};

use crate::{PlanProject, PlanTurnErrorCode, PlanTurnStatus};

/// Base path for the planned single-record Exploration lookup.
pub const EXPLORATIONS_PATH: &str = "/v1/explorations";

/// Wire record for a scoped Exploration linked to a single Plan turn.
///
/// This type describes the JSON shape, not the semantic validity of its contents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exploration {
    /// Host-issued UUID of this Exploration.
    pub exploration_id: String,
    /// UUID of the Plan submission that created this Exploration.
    pub request_id: String,
    /// Current lifecycle state, using the same vocabulary as Plan turns.
    pub status: PlanTurnStatus,
    /// Visible answer text so far, including partial findings on failure or interruption.
    pub findings_text: String,
    /// Terminal reason, or null while running or after successful completion.
    pub error_code: Option<PlanTurnErrorCode>,
    /// ID of the member Project that could not be explored, or null otherwise.
    pub error_project_id: Option<String>,
    /// Selected Projects in canonical order, with null commits until pinned.
    pub project_scope: Vec<PlanProject>,
}

/// Error code for the planned Exploration lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplorationHttpErrorCode {
    /// The supplied Exploration ID is malformed.
    InvalidRequest,
    /// The supplied ID is valid but there is no matching Exploration.
    ExplorationNotFound,
    /// The Host could not read the Exploration store.
    StoreUnavailable,
}

/// JSON error body for a failed Exploration lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExplorationHttpError {
    /// Stable code for the lookup failure.
    pub code: ExplorationHttpErrorCode,
}
