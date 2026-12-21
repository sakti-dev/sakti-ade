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
    pub delivery: Option<InstructionDelivery>,
    pub turn_context: Option<String>,
    pub refresh_reason: Option<String>,
    pub observation: Arc<OnceLock<TurnObservation>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct SessionPosition {
    pub role: String,
    pub conversation_id: String,
    pub authority_revision: String,
    pub instructions_revision: String,
    pub context_revision: String,
    pub covered_exchange: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct ContinuityState {
    pub refresh_pending: bool,
    pub refresh_reason: Option<String>,
    pub seen_compaction: Option<String>,
    pub usage: Option<UsageSample>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct UsageSample {
    pub basis: String,
    pub occupied_tokens: u64,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct TurnObservation {
    pub compaction_id: Option<String>,
    pub usage: Option<UsageSample>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum InstructionDelivery {
    Native,
    FallbackInitial,
    FallbackRefresh,
    Retained,
}

impl InstructionDelivery {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::FallbackInitial => "fallback_initial",
            Self::FallbackRefresh => "fallback_refresh",
            Self::Retained => "retained",
        }
    }
}
