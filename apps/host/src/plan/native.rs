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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vibe_session: Option<VibeSession>,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct VibeSession {
    pub files: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Default)]
pub(crate) struct NativePlan {
    pub previous: Option<Arc<Checkpoint>>,
    pub completed: Arc<OnceLock<Checkpoint>>,
}
