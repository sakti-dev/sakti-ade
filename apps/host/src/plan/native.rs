use sakti_protocol::AgentSelection;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock};

#[derive(Deserialize, Serialize)]
pub(crate) struct Checkpoint {
    pub selection: AgentSelection,
    pub session_id: String,
    pub profile: String,
    pub binding_salt: String,
    pub history: String,
}

#[derive(Clone, Default)]
pub(crate) struct NativePlan {
    pub previous: Option<Arc<Checkpoint>>,
    pub completed: Arc<OnceLock<Checkpoint>>,
}
