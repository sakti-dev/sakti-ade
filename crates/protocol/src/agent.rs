//! Shared wire contracts for parallel implementation.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Base route for AGENTS_PATH.
pub const AGENTS_PATH: &str = "/v1/agents";

/// Base route for AGENT_PROFILES_PATH.
pub const AGENT_PROFILES_PATH: &str = "/v1/agent-profiles";

/// Base route for AGENT_PREFERENCES_PATH.
pub const AGENT_PREFERENCES_PATH: &str = "/v1/agent-preferences";

/// Read-only, credential-free role readiness discovery.
pub const AGENT_ROLE_CAPABILITIES_PATH: &str = "/v1/agent-role-capabilities";

/// Wire states for AgentAvailability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAvailability {
    /// Supported adapter and executable are available; authentication is checked at execution.
    Available,
    /// Executable or configured installation is unavailable.
    Unavailable,
    /// Detected runtime has no execution adapter yet.
    Unsupported,
}

/// Wire representation of AgentConfiguration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentConfiguration {
    /// Stable Host catalog key, not an executable path.
    pub agent_id: String,
    /// Null uses the runtime default.
    pub model: Option<String>,
    /// Only advertised runtime options; empty uses defaults.
    pub options: BTreeMap<String, String>,
}

/// Wire representation of AgentModel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentModel {
    /// Provider model identifier.
    pub model_id: String,
    /// Human-readable model label.
    pub name: String,
}

/// Wire representation of AgentOption.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentOption {
    /// Runtime option key.
    pub option_id: String,
    /// Human-readable option label.
    pub name: String,
    /// Nonempty permitted encoded values; booleans use true/false strings.
    pub values: Vec<String>,
}

/// Wire representation of AgentDescriptor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentDescriptor {
    /// Stable runtime key.
    pub agent_id: String,
    /// Runtime display name.
    pub name: String,
    /// Discovery result, never proof of successful authentication.
    pub availability: AgentAvailability,
    /// Known supported models; empty supports default only.
    pub models: Vec<AgentModel>,
    /// Advertised supported options.
    pub options: Vec<AgentOption>,
}

/// Wire representation of AgentCatalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentCatalog {
    /// Detected or supported runtimes in stable ID order.
    pub agents: Vec<AgentDescriptor>,
}

/// Wire representation of AgentSelection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentSelection {
    /// Complete selected configuration.
    pub configuration: AgentConfiguration,
    /// Optional provenance; configuration is a snapshot, not a mutable reference.
    pub profile_id: Option<String>,
}

/// Wire representation of AgentProfile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentProfile {
    /// Host-issued UUID.
    pub profile_id: String,
    /// User-selected reusable name.
    pub name: String,
    /// Saved runtime configuration.
    pub selection: AgentConfiguration,
}

/// Wire representation of AgentProfiles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentProfiles {
    /// Profiles in creation order; fresh storage is empty.
    pub profiles: Vec<AgentProfile>,
}

/// Wire representation of CreateAgentProfile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateAgentProfile {
    /// Idempotent create operation UUID.
    pub request_id: String,
    /// Nonblank display name.
    pub name: String,
    /// Configuration to save.
    pub selection: AgentConfiguration,
}

/// Wire representation of AgentPreference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPreference {
    /// Catalog identity, retained while unavailable.
    pub agent_id: String,
    /// Explicit favorite flag.
    pub pinned: bool,
    /// Count of deduplicated manual selections, saturating at u32 max.
    pub explicit_selections: u32,
}

/// Wire representation of AgentPreferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentPreferences {
    /// Optimistic revision, initially zero.
    pub revision: u32,
    /// Explicit default or null; rankings never set this.
    pub default_selection: Option<AgentSelection>,
    /// Independent default for the next new Plan answer.
    #[serde(default)]
    pub plan_selection: Option<AgentSelection>,
    /// Independent default for newly queued Verify reviewers.
    #[serde(default)]
    pub verify_selection: Option<AgentSelection>,
    /// Saved ranking inputs, not execution permissions.
    pub agents: Vec<AgentPreference>,
    /// Runtime IDs disabled by the user. All runtimes are enabled by default.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_agent_ids: Vec<String>,
}

/// A change to one runtime's availability for new runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeEnablement {
    pub agent_id: String,
    pub enabled: bool,
}

/// Wire representation of UpdateAgentPreferences.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateAgentPreferences {
    /// Idempotent operation UUID.
    pub request_id: String,
    /// Revision shown to the user.
    pub expected_revision: u32,
    /// Replacement explicit default.
    pub default_selection: Option<AgentSelection>,
    /// Replacement set of explicit favorite IDs.
    pub pinned_agent_ids: Vec<String>,
    /// Omission preserves runtime enablement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_enablement: Option<RuntimeEnablement>,
    /// Missing preserves the role default; present null clears it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "role_update"
    )]
    pub plan_selection: Option<Option<AgentSelection>>,
    /// Missing preserves the role default; present null clears it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "role_update"
    )]
    pub verify_selection: Option<Option<AgentSelection>>,
}

#[allow(
    clippy::option_option,
    reason = "Wire distinguishes omitted and explicit null"
)]
fn role_update<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Option<AgentSelection>>, D::Error> {
    Option::<AgentSelection>::deserialize(input).map(Some)
}

/// Static role readiness; a configured session still checks authentication at dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRoleReadiness {
    /// Read-only policy can be enforced; login still needs preflight.
    AuthenticationUnverified,
    /// The latest executable-bound preflight reported a missing login.
    AuthenticationRequired,
    /// No matching executable or verified managed installation was observed.
    RuntimeUnavailable,
    /// A runtime was observed, but the adapter or API shape is incompatible.
    AdapterIncompatible,
    /// No enforced policy for this provider and role.
    PolicyUnsupported,
    /// The saved override's model or options no longer match discovery.
    SelectionUnavailable,
}

/// The Plan and Verify observations for one provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRoleCapability {
    /// Stable catalog agent ID.
    pub agent_id: String,
    /// Plan role readiness.
    pub plan: AgentRoleReadiness,
    /// Independent reviewer readiness.
    pub verify: AgentRoleReadiness,
}

/// Credential-free read-only role capabilities, additive to the Agent catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentRoleCapabilities {
    /// Observations in catalog order.
    pub agents: Vec<AgentRoleCapability>,
}

/// Wire representation of RecordAgentSelection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordAgentSelection {
    /// Deduplicates this explicit user action.
    pub request_id: String,
    /// A selection made manually by the user.
    pub selection: AgentSelection,
}

/// Stable simple error response shared by agent and Mission services.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceError {
    /// Machine-readable code; see the frozen HTTP status mapping.
    pub code: ServiceErrorCode,
}

/// Simple service failure codes; proposal conflicts use their richer DTO.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceErrorCode {
    /// invalid request.
    InvalidRequest,
    /// request id conflict.
    RequestIdConflict,
    /// stale revision.
    StaleRevision,
    /// request too large.
    RequestTooLarge,
    /// unknown agent.
    UnknownAgent,
    /// agent unavailable.
    AgentUnavailable,
    /// unsupported configuration.
    UnsupportedConfiguration,
    /// profile mismatch.
    ProfileMismatch,
    /// store unavailable.
    StoreUnavailable,
    /// profile limit reached.
    ProfileLimitReached,
    /// revision exhausted.
    RevisionExhausted,
    /// proposal not found.
    ProposalNotFound,
    /// mission not found.
    MissionNotFound,
    /// origin turn not found.
    OriginTurnNotFound,
    /// leader attempt conflict.
    LeaderAttemptConflict,
    /// unknown project.
    UnknownProject,
    /// project unavailable.
    ProjectUnavailable,
    /// base unavailable.
    BaseUnavailable,
    /// exploration unavailable.
    ExplorationUnavailable,
    /// origin turn not completed.
    OriginTurnNotCompleted,
    /// selection required.
    SelectionRequired,
}
