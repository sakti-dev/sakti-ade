/** Shared installation/preflight wire shapes. Nullable output fields are explicit. */
export type AgentInstallState = "not_installed" | "installing" | "installed" | "failed" | "unsupported_platform";
export type AgentInstallError = "unavailable_toolchain" | "prerequisite_missing" | "invalid_manifest" | "download_failed" | "checksum_mismatch" | "unsafe_archive" | "extraction_failed" | "preflight_failed" | "interrupted" | "store_unavailable";
export type AgentProbeStatus = "ready" | "auth_required" | "unavailable" | "incompatible" | "policy_unsupported";
export interface InstallAgentRequest { request_id: string; expected_version: string }
export interface AgentInstallation {
  agent_id: string;
  requested_version: string;
  request_id: string | null;
  active_version: string | null;
  state: AgentInstallState;
  error_code: AgentInstallError | null;
}
/** Structural equivalent of the existing AgentDescriptor; no Client implementation dependency. */
export interface InstallationCatalogEntry {
  agent_id: string;
  name: string;
  availability: "available" | "unavailable" | "unsupported";
  models: { model_id: string; name: string }[];
  options: { option_id: string; name: string; values: string[] }[];
}
export interface AgentProbe {
  agent_id: string;
  status: AgentProbeStatus;
  protocol_version: number | null;
  sign_in_hint: string | null;
  catalog: InstallationCatalogEntry | null;
}
