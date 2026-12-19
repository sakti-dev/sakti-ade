import { hostOrigin } from "~/shared/host/host-connection";
import type { AgentConfiguration, AgentSelection } from "~/contracts/agent-selection";
export type { AgentConfiguration, AgentSelection } from "~/contracts/agent-selection";

export interface AgentModel {
  model_id: string;
  name: string;
}
export interface ModelPreferences {
  revision: number;
  hidden: string[];
  favorites: string[];
  order: string[];
  custom: string[];
}
export interface AgentOption {
  option_id: string;
  name: string;
  values: string[];
}
export interface AgentDescriptor {
  agent_id: string;
  name: string;
  availability: "available" | "unavailable" | "unsupported";
  models: AgentModel[];
  options: AgentOption[];
}
export interface AgentProfile {
  profile_id: string;
  name: string;
  selection: AgentConfiguration;
}
export interface AgentPreference {
  agent_id: string;
  pinned: boolean;
  explicit_selections: number;
}
export interface AgentCatalog {
  agents: AgentDescriptor[];
}
export interface AgentProfiles {
  profiles: AgentProfile[];
}
export interface AgentPreferences {
  revision: number;
  default_selection: AgentSelection | null;
  agents: AgentPreference[];
  disabled_agent_ids?: string[];
}
export type RuntimeEnablement = { agent_id: string; enabled: boolean };
export interface AgentData {
  catalog: AgentCatalog;
  profiles: AgentProfiles;
  preferences: AgentPreferences;
}

type Guard<T> = (v: unknown) => v is T;
const object = (v: unknown): v is Record<string, unknown> =>
  typeof v === "object" && v !== null && !Array.isArray(v);
const bytes = (s: string) => new TextEncoder().encode(s).length;
const text = (v: unknown, n: number): v is string =>
  typeof v === "string" && v.length > 0 && bytes(v) <= n;
export const profileName = (v: unknown): v is string =>
  // oxlint-disable-next-line eslint/no-control-regex -- Profile names reject control characters.
  text(v, 128) && !!v.trim() && !/[\u0000-\u001f\u007f-\u009f]/.test(v);
const label = (v: unknown): v is string => typeof v === "string" && !!v.trim();
const id = (v: unknown): v is string => typeof v === "string" && /^[a-z][a-z0-9-]{0,63}$/.test(v);
const uuid = (v: unknown): v is string =>
  typeof v === "string" &&
  /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(v);
const u32 = (v: unknown): v is number =>
  typeof v === "number" && Number.isInteger(v) && v >= 0 && v <= 0xffff_ffff;
const optionValue = (v: unknown): v is string => typeof v === "string" && bytes(v) <= 256;
function list<T>(v: unknown, limit: number, ok: Guard<T>, key: (x: T) => string): v is T[] {
  return (
    Array.isArray(v) && v.length <= limit && v.every(ok) && new Set(v.map(key)).size === v.length
  );
}
const model = (v: unknown): v is AgentModel => object(v) && text(v.model_id, 256) && label(v.name);
const option = (v: unknown): v is AgentOption =>
  object(v) &&
  text(v.option_id, 64) &&
  label(v.name) &&
  list(v.values, 64, optionValue, (s) => s) &&
  v.values.length > 0;
const descriptor = (v: unknown): v is AgentDescriptor =>
  object(v) &&
  id(v.agent_id) &&
  label(v.name) &&
  (v.availability === "available" ||
    v.availability === "unavailable" ||
    v.availability === "unsupported") &&
  list(v.models, 256, model, (m) => m.model_id) &&
  list(v.options, 32, option, (o) => o.option_id);
export const isConfiguration = (v: unknown): v is AgentConfiguration =>
  object(v) &&
  id(v.agent_id) &&
  (v.model === null || text(v.model, 256)) &&
  object(v.options) &&
  Object.keys(v.options).length <= 32 &&
  Object.entries(v.options).every(([k, x]) => text(k, 64) && optionValue(x));
export const isSelection = (v: unknown): v is AgentSelection =>
  object(v) && isConfiguration(v.configuration) && (v.profile_id === null || uuid(v.profile_id));
const profile = (v: unknown): v is AgentProfile =>
  object(v) && uuid(v.profile_id) && profileName(v.name) && isConfiguration(v.selection);
const preference = (v: unknown): v is AgentPreference =>
  object(v) && id(v.agent_id) && typeof v.pinned === "boolean" && u32(v.explicit_selections);
export const isCatalog = (v: unknown): v is AgentCatalog =>
  object(v) && list(v.agents, 128, descriptor, (a) => a.agent_id);
export const isProfiles = (v: unknown): v is AgentProfiles =>
  object(v) && list(v.profiles, 128, profile, (p) => p.profile_id);
export const isPreferences = (v: unknown): v is AgentPreferences =>
  object(v) &&
  u32(v.revision) &&
  (v.default_selection === null || isSelection(v.default_selection)) &&
  (v.disabled_agent_ids === undefined || list(v.disabled_agent_ids, 128, id, (entry) => entry)) &&
  list(v.agents, 128, preference, (a) => a.agent_id);

const codes = {
  invalid_request: [400, "The Host rejected these settings."],
  request_id_conflict: [
    409,
    "This action ID was used for a different request. Reload before trying again.",
  ],
  stale_revision: [409, "Preferences changed. Reload and review them before saving."],
  profile_limit_reached: [409, "All 128 profile slots are in use."],
  revision_exhausted: [409, "The Host cannot record any more preference changes."],
  request_too_large: [413, "These settings exceed the Host’s size limit."],
  unknown_agent: [422, "This agent is no longer in the catalog."],
  agent_unavailable: [422, "This agent is unavailable on this Host."],
  unsupported_configuration: [422, "The Host does not support this configuration."],
  profile_mismatch: [422, "The configuration does not match the saved profile."],
  store_unavailable: [503, "The Host could not access agent settings."],
} as const;
export type AgentCode = keyof typeof codes;
export class AgentError extends Error {
  constructor(readonly code: AgentCode) {
    super(codes[code][1]);
  }
}

const catalogs = "/v1/agents",
  profiles = "/v1/agent-profiles",
  preferences = "/v1/agent-preferences";
async function request<T>(
  path: string,
  method: "GET" | "POST" | "PUT",
  status: number[],
  valid: Guard<T>,
  signal: AbortSignal,
  payload?: unknown,
): Promise<T> {
  const body = payload === undefined ? undefined : JSON.stringify(payload);
  if (body !== undefined && bytes(body) > 65536) throw new AgentError("request_too_large");
  const response = await fetch(hostOrigin + path, {
    method,
    body,
    headers: body === undefined ? undefined : { "Content-Type": "application/json" },
    cache: "no-store",
    redirect: "error",
    signal: AbortSignal.any([signal, AbortSignal.timeout(5000)]),
  });
  const data: unknown = await response.json();
  if (status.includes(response.status) && valid(data)) return data;
  if (
    object(data) &&
    typeof data.code === "string" &&
    Object.prototype.hasOwnProperty.call(codes, data.code)
  ) {
    const code = data.code as AgentCode;
    if (codes[code][0] === response.status) throw new AgentError(code);
  }
  throw new Error("Invalid Host response");
}
export async function loadAgentCatalog(signal: AbortSignal) {
  const catalog = await request(catalogs, "GET", [200], isCatalog, signal);
  return {
    agents: catalog.agents.map((agent) =>
      agent.agent_id === "pi" ? { ...agent, name: "Pi" } : agent,
    ),
  };
}

function isModelPreferences(value: unknown): value is ModelPreferences {
  return (
    object(value) &&
    typeof value.revision === "number" &&
    Number.isSafeInteger(value.revision) &&
    value.revision >= 0 &&
    [value.hidden, value.favorites, value.order, value.custom].every(
      (list) =>
        Array.isArray(list) && list.length <= 128 && list.every((entry) => text(entry, 256)),
    )
  );
}

export function loadModelPreferences(agent: string, signal: AbortSignal) {
  return request(
    `${catalogs}/${encodeURIComponent(agent)}/model-preferences`,
    "GET",
    [200],
    isModelPreferences,
    signal,
  );
}

export function saveModelPreferences(agent: string, prefs: ModelPreferences, signal: AbortSignal) {
  return request(
    `${catalogs}/${encodeURIComponent(agent)}/model-preferences`,
    "PUT",
    [200],
    isModelPreferences,
    signal,
    prefs,
  );
}

export async function loadAgents(signal: AbortSignal): Promise<AgentData> {
  const [catalog, saved, prefs] = await Promise.all([
    loadAgentCatalog(signal),
    request(profiles, "GET", [200], isProfiles, signal),
    request(preferences, "GET", [200], isPreferences, signal),
  ]);
  return { catalog, profiles: saved, preferences: prefs };
}
export function sameConfiguration(a: AgentConfiguration, b: AgentConfiguration) {
  return (
    a.agent_id === b.agent_id &&
    a.model === b.model &&
    Object.keys(a.options).length === Object.keys(b.options).length &&
    Object.entries(a.options).every(
      ([k, v]) => Object.prototype.hasOwnProperty.call(b.options, k) && b.options[k] === v,
    )
  );
}
// Persist supported but temporarily unavailable settings. Execution never substitutes another agent.
export function issue(
  data: AgentData,
  selection: AgentSelection,
  requireAvailable: boolean,
  customModels: readonly string[] = [],
): AgentCode | null {
  if (!isSelection(selection)) return "invalid_request";
  const c = selection.configuration;
  const agent = data.catalog.agents.find((a) => a.agent_id === c.agent_id);
  if (!agent) return "unknown_agent";
  if (requireAvailable && data.preferences.disabled_agent_ids?.includes(c.agent_id))
    return "agent_unavailable";
  if (
    agent.availability === "unsupported" ||
    (c.model !== null &&
      !customModels.includes(c.model) &&
      !agent.models.some((m) => m.model_id === c.model)) ||
    !Object.entries(c.options).every(([k, v]) =>
      agent.options.some((o) => o.option_id === k && o.values.includes(v)),
    )
  ) {
    return "unsupported_configuration";
  }
  if (
    selection.profile_id !== null &&
    !data.profiles.profiles.some(
      (p) => p.profile_id === selection.profile_id && sameConfiguration(p.selection, c),
    )
  )
    return "profile_mismatch";
  return requireAvailable && agent.availability !== "available" ? "agent_unavailable" : null;
}
export function ranked(data: AgentData): AgentDescriptor[] {
  const scores = new Map(data.preferences.agents.map((p) => [p.agent_id, p]));
  return [...data.catalog.agents].sort((a, b) => {
    const l = scores.get(a.agent_id),
      r = scores.get(b.agent_id);
    return (
      Number(r?.pinned ?? false) - Number(l?.pinned ?? false) ||
      (r?.explicit_selections ?? 0) - (l?.explicit_selections ?? 0) ||
      (a.agent_id < b.agent_id ? -1 : a.agent_id > b.agent_id ? 1 : 0)
    );
  });
}
export function recordPick(request_id: string, selection: AgentSelection, signal: AbortSignal) {
  if (!uuid(request_id) || !isSelection(selection)) throw new AgentError("invalid_request");
  return request(preferences + "/selections", "POST", [200], isPreferences, signal, {
    request_id,
    selection,
  });
}
export function savePreferences(
  request_id: string,
  expected_revision: number,
  default_selection: AgentSelection | null,
  pinned_agent_ids: string[],
  signal: AbortSignal,
  runtime_enablement?: RuntimeEnablement,
) {
  if (
    !uuid(request_id) ||
    !u32(expected_revision) ||
    !(default_selection === null || isSelection(default_selection)) ||
    !list(pinned_agent_ids, 128, id, (x) => x)
  )
    throw new AgentError("invalid_request");
  return request(preferences, "PUT", [200], isPreferences, signal, {
    request_id,
    expected_revision,
    default_selection,
    pinned_agent_ids,
    ...(runtime_enablement ? { runtime_enablement } : {}),
  });
}
