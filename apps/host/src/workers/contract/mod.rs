//! Shared boundary for provider-specific Worker runtime adapters.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    AskForApproval,
    AcceptEdits,
    FullAccess,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Enforcement {
    Native,
    HostBridge,
    NativeWithHostBridge,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Resume {
    NoPendingAction,
    RequiresFreshApproval,
    VerifiedActionOnly,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModeCapability {
    pub mode: Mode,
    pub enforcement: Enforcement,
    pub restart_on_change: bool,
    pub pending_action_resume: Resume,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderCapability {
    pub agent_id: String,
    pub ready: bool,
    pub modes: Vec<ModeCapability>,
    pub blocker: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityCatalog {
    pub providers: Vec<ProviderCapability>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PermissionProof {
    pub attempt_id: String,
    pub permission_id: String,
    pub action_sha256: String,
    pub context_sha256: String,
}

/// One private local policy bridge, created by the Host for one Pi process.
/// The secret is ephemeral and must never be serialized into logs or state.
pub struct PiRestriction {
    pub extension_path: std::path::PathBuf,
    pub socket_path: std::path::PathBuf,
    pub secret: String,
}
