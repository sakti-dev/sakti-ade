//! Managed runtime installation and credential-free preflight status.
use crate::AgentDescriptor;
use serde::{Deserialize, Serialize};

/// Values for AgentInstallState.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentInstallState {
    /// NotInstalled state.
    NotInstalled,
    /// Installing state.
    Installing,
    /// Installed state.
    Installed,
    /// Failed state.
    Failed,
    /// UnsupportedPlatform state.
    UnsupportedPlatform,
}

/// Values for AgentInstallError.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentInstallError {
    /// UnavailableToolchain state.
    UnavailableToolchain,
    /// PrerequisiteMissing state.
    PrerequisiteMissing,
    /// InvalidManifest state.
    InvalidManifest,
    /// DownloadFailed state.
    DownloadFailed,
    /// ChecksumMismatch state.
    ChecksumMismatch,
    /// UnsafeArchive state.
    UnsafeArchive,
    /// ExtractionFailed state.
    ExtractionFailed,
    /// PreflightFailed state.
    PreflightFailed,
    /// Interrupted state.
    Interrupted,
    /// StoreUnavailable state.
    StoreUnavailable,
}

/// Values for AgentProbeStatus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentProbeStatus {
    /// Ready state.
    Ready,
    /// AuthRequired state.
    AuthRequired,
    /// Unavailable state.
    Unavailable,
    /// Incompatible state.
    Incompatible,
    /// PolicyUnsupported state.
    PolicyUnsupported,
}

/// Wire shape for InstallAgentRequest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallAgentRequest {
    /// Idempotent installation operation UUID.
    pub request_id: String,
    /// Exact version in the reviewed pinned registry record.
    pub expected_version: String,
}

/// Wire shape for AgentInstallation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentInstallation {
    /// Stable Sakti agent key.
    pub agent_id: String,
    /// Reviewed version to install.
    pub requested_version: String,
    /// Latest operation UUID or null before an installation request.
    pub request_id: Option<String>,
    /// Last working managed version; retained during a failed update.
    pub active_version: Option<String>,
    /// Current installation operation state.
    pub state: AgentInstallState,
    /// Sanitized failure category, or null.
    pub error_code: Option<AgentInstallError>,
}

/// Wire shape for AgentProbe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentProbe {
    /// Stable Sakti agent key.
    pub agent_id: String,
    /// Initialize/setup compatibility and auth outcome, not model task success.
    pub status: AgentProbeStatus,
    /// Negotiated ACP version, if known.
    pub protocol_version: Option<u32>,
    /// Predefined safe instruction, never provider stderr or credentials.
    pub sign_in_hint: Option<String>,
    /// Advertised models/options when safely discovered.
    pub catalog: Option<AgentDescriptor>,
}
