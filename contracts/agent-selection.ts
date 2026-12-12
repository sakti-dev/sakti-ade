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
