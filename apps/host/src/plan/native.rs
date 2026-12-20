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

/// Salted identity only; never store raw model configuration or credentials.
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct PiPreOffer {
    pub runtime: String,
    pub salt: String,
    pub profile: String,
}

#[derive(Clone, Default)]
pub(crate) struct NativePlan {
    // Set only after Pi and its bridge are stopped, before either a tool grant
    // or the prompt was offered. A pre-turn checkpoint is not this evidence.
    pub stopped_before_offer: Arc<OnceLock<PiPreOffer>>,
    pub required_onboarding_identity: Option<PiPreOffer>,
    pub previous: Option<Arc<Checkpoint>>,
    pub completed: Arc<OnceLock<Checkpoint>>,
}
