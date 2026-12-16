import { hostOrigin } from "~/shared/host/host-connection";
import { isScope, isUuidV4, parseLifecycle, type PlanTurn, type ProjectScope } from "./plan-api";
import { object, scopeLimit } from "~/domains/project/projects-api";

export interface Exploration {
  exploration_id: string;
  request_id: string;
  status: PlanTurn["status"];
  findings_text: string;
  error_code: PlanTurn["error_code"];
  error_project_id: string | null;
  project_scope: ProjectScope[];
}

export function parseExploration(value: unknown): Exploration {
  const invalid = () => new Error("Invalid Exploration");
  if (
    !object(value) ||
    !isUuidV4(value.exploration_id) ||
    !isUuidV4(value.request_id) ||
    typeof value.findings_text !== "string" ||
    (value.error_project_id !== null && !isUuidV4(value.error_project_id))
  )
    throw invalid();
  const scope = value.project_scope;
  if (
    !Array.isArray(scope) ||
    scope.length < 1 ||
    scope.length > scopeLimit ||
    !scope.every(isScope) ||
    !scope.every(
      (p, i) => isUuidV4(p.project_id) && (i === 0 || scope[i - 1].project_id < p.project_id),
    )
  )
    throw invalid();
  return {
    exploration_id: value.exploration_id,
    request_id: value.request_id,
    findings_text: value.findings_text,
    project_scope: scope,
    ...parseLifecycle(value, value.findings_text, scope),
  };
}

type Lookup = Exploration | null; // null is only a validated exploration_not_found

export function decodeLookup(id: string, status: number, body: unknown): Lookup {
  if (status === 404 && object(body) && body.code === "exploration_not_found") return null;
  if (status === 400 && object(body) && body.code === "invalid_request")
    throw new Error("Invalid Exploration request");
  if (status === 503 && object(body) && body.code === "store_unavailable")
    throw new Error("Exploration store unavailable");
  if (status !== 200) throw new Error("Unexpected Exploration response");
  const record = parseExploration(body);
  if (record.exploration_id !== id) throw new Error("Unexpected Exploration");
  return record;
}

export async function loadExploration(id: string, signal: AbortSignal): Promise<Lookup> {
  if (!isUuidV4(id)) throw new Error("Invalid Exploration ID");
  const response = await fetch(hostOrigin + "/v1/explorations/" + id, {
    method: "GET",
    cache: "no-store",
    redirect: "error",
    signal: AbortSignal.any([signal, AbortSignal.timeout(5_000)]),
  });
  return decodeLookup(id, response.status, await response.json());
}

export type DetailState = {
  phase: "loading" | "ready" | "missing" | "error";
  record: Exploration | null;
};

type Later = (read: () => void, delay: number) => () => void;
const after: Later = (read, delay) => {
  const timer = setTimeout(read, delay);
  return () => clearTimeout(timer);
};

// One reader per open detail. It has no reference to the Plan submit path.
// The injected read/clock also let tests drive a late response after disposal.
export function explorationReader(
  id: string,
  publish: (state: DetailState) => void,
  lookup = loadExploration,
  later: Later = after,
) {
  const controller = new AbortController();
  let active = false;
  let cancelTimer: (() => void) | undefined;
  let record: Exploration | null = null;

  async function refresh() {
    if (active || controller.signal.aborted) return;
    cancelTimer?.();
    cancelTimer = undefined;
    active = true;
    try {
      const result = await lookup(id, controller.signal);
      if (controller.signal.aborted) return;
      record = result;
      publish({ phase: result ? "ready" : "missing", record });
      if (result?.status === "running" && !controller.signal.aborted) {
        cancelTimer = later(() => void refresh(), 500);
      }
    } catch {
      if (!controller.signal.aborted) publish({ phase: "error", record });
    } finally {
      active = false;
    }
  }

  return {
    refresh,
    dispose() {
      controller.abort();
      cancelTimer?.();
      cancelTimer = undefined;
    },
  };
}
