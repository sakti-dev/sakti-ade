// Read-only fallback for an unset picker: never create a profile or count a suggestion as an explicit pick.
import { invalid, request } from "../api";
import {
  agentId,
  bounded,
  list,
  nonblank,
  record,
  selection,
  u32,
  type AgentSelection,
} from "../wire";
interface Option {
  option_id: string;
  name: string;
  values: string[];
}
interface Runtime {
  agent_id: string;
  name: string;
  availability: string;
  models: { model_id: string; name: string }[];
  options: Option[];
}
const text = (x: unknown): x is string => typeof x === "string" && !!x.trim();
const value = (x: unknown): x is string => bounded(x, 256);
function ids<T>(xs: T[], key: (x: T) => string) {
  return new Set(xs.map(key)).size === xs.length;
}
function runtime(x: unknown): x is Runtime {
  const model = (m: unknown): m is Runtime["models"][number] =>
    record(m) && nonblank(m.model_id, 256) && text(m.name);
  const option = (o: unknown): o is Option =>
    record(o) &&
    nonblank(o.option_id, 64) &&
    text(o.name) &&
    list(o.values, 64, value) &&
    ids(o.values, (v) => v);
  return (
    record(x) &&
    agentId(x.agent_id) &&
    text(x.name) &&
    (x.availability === "available" ||
      x.availability === "unavailable" ||
      x.availability === "unsupported") &&
    list(x.models, 256, model) &&
    ids(x.models, (m) => m.model_id) &&
    list(x.options, 32, option) &&
    ids(x.options, (o) => o.option_id)
  );
}
export async function defaultLeader(signal: AbortSignal): Promise<AgentSelection | null> {
  const [prefs, catalog] = await Promise.all([
    request("/v1/agent-preferences", signal, [200]),
    request("/v1/agents", signal, [200]),
  ]);
  const pref = (p: unknown): p is { agent_id: string } =>
    record(p) && agentId(p.agent_id) && typeof p.pinned === "boolean" && u32(p.explicit_selections);
  if (
    !record(prefs) ||
    !u32(prefs.revision) ||
    !(prefs.default_selection === null || selection(prefs.default_selection)) ||
    !list(prefs.agents, 128, pref) ||
    !ids(prefs.agents, (p) => p.agent_id) ||
    !record(catalog) ||
    !list(catalog.agents, 128, runtime) ||
    !ids(catalog.agents, (a) => a.agent_id)
  )
    throw invalid();
  if (prefs.default_selection !== null) {
    // Preserve configured choices (including temporarily unavailable runtimes), not a ranking.
    return prefs.default_selection;
  }
  const available = catalog.agents.filter((a) => a.availability === "available");
  return available.length === 1
    ? {
        configuration: { agent_id: available[0].agent_id, model: null, options: {} },
        profile_id: null,
      }
    : null;
}
