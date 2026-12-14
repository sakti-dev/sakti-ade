/** Shared Client wire shapes; optional profiles do not imply persistent agent sessions. */
export interface AgentConfiguration {
  agent_id: string;
  model: string | null;
  options: Record<string, string>;
}

/** Configuration snapshot plus optional saved-profile provenance. */
export interface AgentSelection {
  configuration: AgentConfiguration;
  profile_id: string | null;
}

/** Added to GET /v1/agent-preferences; absent on older Hosts. */
export interface AgentRoleDefaults {
  plan_selection?: AgentSelection | null;
  verify_selection?: AgentSelection | null;
}

/** On PUT, a missing key preserves the role; an explicit null clears it. */
export type AgentRoleDefaultsUpdate = AgentRoleDefaults;

export type AgentRoleReadiness =
  | "authentication_unverified"
  | "authentication_required"
  | "runtime_unavailable"
  | "adapter_incompatible"
  | "policy_unsupported"
  | "selection_unavailable";

/** GET /v1/agent-role-capabilities. Authentication is checked at dispatch. */
export interface AgentRoleCapabilities {
  agents: { agent_id: string; plan: AgentRoleReadiness; verify: AgentRoleReadiness }[];
}
