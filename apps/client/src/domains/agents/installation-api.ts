import type {
  AgentInstallation,
  AgentInstallError,
  AgentProbe,
  InstallAgentRequest,
} from "~/contracts/installation";
import { hostOrigin } from "~/shared/host/host-connection";
import { isCatalog } from "./api";

export type { AgentInstallation, AgentProbe, InstallAgentRequest };
const dict = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);
const id = (v: unknown): v is string => typeof v === "string" && /^[a-z][a-z0-9-]{0,63}$/.test(v);
const uuid = (v: unknown): v is string =>
  typeof v === "string" &&
  /^[a-f0-9]{8}-[a-f0-9]{4}-4[a-f0-9]{3}-[89ab][a-f0-9]{3}-[a-f0-9]{12}$/.test(v);
// An opaque, printable registry version, not a path, shell expression or version range.
const version = (v: unknown): v is string =>
  typeof v === "string" && /^[A-Za-z0-9][A-Za-z0-9._+-]{0,127}$/.test(v);
const own = (v: object, key: unknown): key is string =>
  typeof key === "string" && Object.prototype.hasOwnProperty.call(v, key);

export const installFailure: Record<AgentInstallError, string> = {
  unavailable_toolchain: "The required package tool is unavailable.",
  prerequisite_missing: "A runtime prerequisite is missing.",
  invalid_manifest: "The registry manifest could not be validated.",
  download_failed: "The download failed.",
  checksum_mismatch: "The download did not match its checksum.",
  unsafe_archive: "The archive contains unsafe entries.",
  extraction_failed: "The archive could not be unpacked.",
  preflight_failed: "The new version failed its compatibility check.",
  interrupted: "The Host stopped before installation finished.",
  store_unavailable: "The Host could not save the installation.",
};
export function isInstallation(v: unknown): v is AgentInstallation {
  if (
    !dict(v) ||
    !id(v.agent_id) ||
    !version(v.requested_version) ||
    !(v.request_id === null || uuid(v.request_id)) ||
    !(v.active_version === null || version(v.active_version))
  )
    return false;
  switch (v.state) {
    case "not_installed":
      return v.request_id === null && v.active_version === null && v.error_code === null;
    case "installing":
      return v.request_id !== null && v.error_code === null;
    case "installed":
      return v.active_version !== null && v.error_code === null;
    case "failed":
      return v.request_id !== null && own(installFailure, v.error_code);
    case "unsupported_platform":
      return v.error_code === null;
    default:
      return false;
  }
}
const safeHint = (v: unknown): v is string =>
  typeof v === "string" &&
  !!v.trim() &&
  new TextEncoder().encode(v).length <= 512 &&
  // oxlint-disable-next-line eslint/no-control-regex -- Displayed probe hints reject control characters.
  !/[\u0000-\u001f\u007f-\u009f\u202a-\u202e\u2066-\u2069]/.test(v);
export function isProbe(v: unknown): v is AgentProbe {
  if (
    !dict(v) ||
    !id(v.agent_id) ||
    !(
      v.protocol_version === null ||
      (typeof v.protocol_version === "number" &&
        Number.isInteger(v.protocol_version) &&
        v.protocol_version > 0 &&
        v.protocol_version <= 0xffff_ffff)
    )
  )
    return false;
  if (
    v.catalog !== null &&
    !(dict(v.catalog) && v.catalog.agent_id === v.agent_id && isCatalog({ agents: [v.catalog] }))
  )
    return false;
  if (v.status === "auth_required") return v.sign_in_hint === null || safeHint(v.sign_in_hint);
  if (v.sign_in_hint !== null) return false;
  switch (v.status) {
    case "ready":
      return (
        (v.protocol_version !== null || v.agent_id === "pi") &&
        (v.catalog === null || (dict(v.catalog) && v.catalog.availability === "available"))
      );
    case "incompatible":
    case "unavailable":
    case "policy_unsupported":
      return true;
    default:
      return false;
  }
}
const errors = {
  invalid_request: [400, "The Host rejected this request."],
  unknown_agent: [404, "This runtime is not managed by the Host."],
  request_id_conflict: [409, "This installation request ID was used for another action."],
  installation_in_progress: [409, "Another installation is in progress."],
  registry_version_conflict: [
    409,
    "The registry version changed. Refresh and review the new version.",
  ],
  request_too_large: [413, "The request exceeds the Host’s size limit."],
  unsupported_platform: [422, "No managed distribution is available for this platform."],
  invalid_configuration: [422, "The runtime configuration is not supported."],
  store_unavailable: [503, "The Host could not access installation status."],
} as const;
export class InstallationError extends Error {
  readonly code: keyof typeof errors;
  constructor(code: keyof typeof errors) {
    super(errors[code][1]);
    this.code = code;
  }
}
async function call<T>(
  agent: string,
  route: "probe" | "installation",
  method: "GET" | "POST",
  accept: number[],
  valid: (v: unknown) => v is T,
  signal: AbortSignal,
  payload?: InstallAgentRequest,
): Promise<T> {
  if (!id(agent)) throw new InstallationError("invalid_request");
  const response = await fetch(hostOrigin + "/v1/agents/" + agent + "/" + route, {
    method,
    ...(payload === undefined
      ? {}
      : { body: JSON.stringify(payload), headers: { "Content-Type": "application/json" } }),
    signal: AbortSignal.any([signal, AbortSignal.timeout(route === "probe" ? 30000 : 8000)]),
    redirect: "error",
    cache: "no-store",
  });
  const raw = await response.text();
  if (raw.length > 1024 * 1024) throw new Error("Invalid Host response");
  const v: unknown = JSON.parse(raw);
  if (accept.includes(response.status) && dict(v) && v.agent_id === agent && valid(v)) return v;
  if (dict(v) && own(errors, v.code)) {
    const code = v.code as keyof typeof errors;
    if (errors[code][0] === response.status) throw new InstallationError(code);
  }
  throw new Error("Invalid Host response");
}
export function readInstallation(agent: string, signal: AbortSignal) {
  return call(agent, "installation", "GET", [200], isInstallation, signal);
}
export async function installAgent(
  agent: string,
  action: InstallAgentRequest,
  signal: AbortSignal,
) {
  if (!uuid(action.request_id) || !version(action.expected_version))
    throw new InstallationError("invalid_request");
  const result = await call(
    agent,
    "installation",
    "POST",
    [200, 202],
    isInstallation,
    signal,
    action,
  );
  if (
    result.request_id !== action.request_id ||
    result.requested_version !== action.expected_version
  )
    throw new Error("Invalid Host response");
  return result;
}
export function probeAgent(agent: string, signal: AbortSignal) {
  return call(agent, "probe", "POST", [200], isProbe, signal);
}
