use sakti_protocol::AgentSelection;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Checkpoint {
    pub selection: AgentSelection,
    pub session_id: String,
    pub profile: String,
    pub binding_salt: String,
    // Legacy checkpoints checked the pinned adapter but did not stamp its
    // executable. Upgrade only after the next successful, authenticated load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_model: Option<String>,
    pub history: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vibe_session: Option<VibeSession>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct VibeSession {
    pub files: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Default)]
pub(crate) struct NativePlan {
    pub previous: Option<Arc<Checkpoint>>,
    pub completed: Arc<OnceLock<Checkpoint>>,
}
