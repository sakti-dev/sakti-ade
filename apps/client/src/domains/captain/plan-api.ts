import { hostOrigin } from "~/shared/host/host-connection";
import type { ChatActivity } from "~/contracts/chat";
import { isChatActivity } from "~/domains/chat/activity-wire";
import { isSelection, sameConfiguration, type AgentSelection } from "~/domains/agents/api";
import { isProjectId, object, scopeLimit } from "~/domains/project/projects-api";

const snapshotUrl = hostOrigin + "/v1/plan";
const turnsUrl = snapshotUrl + "/turns";
const requestTimeoutMs = 5_000;

const failures = [
  "harness_unavailable",
  "index_unavailable",
  "harness_auth_required",
  "harness_failed",
  "harness_timeout",
  "reply_too_large",
  "project_unavailable",
] as const;
type HarnessFailure = (typeof failures)[number];
type Failure = HarnessFailure | "host_interrupted";

export interface ProjectScope {
  project_id: string;
  name: string;
  commit: string | null;
}

export interface PlanTurn {
  request_id: string;
  runtime_operation_id?: string;
  exploration_id: string | null;
  user_text: string;
  assistant_text: string;
  activity?: ChatActivity;
  status: "running" | "completed" | "failed" | "interrupted";
  error_code: Failure | null;
  project_scope: ProjectScope[];
  error_project_id?: string;
  agent_selection?: AgentSelection;
}

export interface Submission {
  request_id: string;
  text: string;
  project_ids?: string[];
  agent_selection?: AgentSelection;
}

export type PlanModels = { scoped: AgentSelection; unscoped: AgentSelection };
type PlanSnapshot = { turns: PlanTurn[]; models: PlanModels | null };

const rejected = {
  400: ["invalid_request"],
  413: ["request_too_large"],
  409: ["request_id_conflict", "turn_in_progress"],
  422: ["unknown_project", "agent_selection_unavailable"],
  503: ["store_unavailable"],
} as const;

type HttpError = (typeof rejected)[keyof typeof rejected][number];
type SubmitResult = { turn: PlanTurn } | { code: HttpError };

const uuidV4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

export function isUuidV4(value: unknown): value is string {
  return typeof value === "string" && value.length === 36 && uuidV4.test(value);
}

export function sameIds(left: readonly string[], right: readonly string[]) {
  if (left.length !== right.length) return false;
  const ordered = [...right].sort();
  return [...left].sort().every((id, index) => id === ordered[index]);
}

export function sameTurn(input: Submission, turn: PlanTurn) {
  return (
    turn.request_id === input.request_id &&
    turn.user_text === input.text &&
    sameAgentSelection(input.agent_selection, turn.agent_selection) &&
    sameIds(
      input.project_ids ?? [],
      turn.project_scope.map((project) => project.project_id),
    )
  );
}

export function sameAgentSelection(a?: AgentSelection, b?: AgentSelection) {
  if (!a || !b) return a === b;
  return a.profile_id === b.profile_id && sameConfiguration(a.configuration, b.configuration);
}

export function isScope(value: unknown): value is ProjectScope {
  return (
    object(value) &&
    isProjectId(value.project_id) &&
    typeof value.name === "string" &&
    value.name.length > 0 &&
    (value.commit === null ||
      (typeof value.commit === "string" && /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/.test(value.commit)))
  );
}

// Both wire records share the same lifecycle; Exploration additionally requires
// explicit nullable keys and canonical, nonempty membership.
export function parseLifecycle(
  value: Record<string, unknown>,
  text: string,
  scope: ProjectScope[],
) {
  const { status, error_code, error_project_id } = value;
  const invalid = () => new Error("Invalid Plan lifecycle");
  if (
    status !== "running" &&
    status !== "completed" &&
    status !== "interrupted" &&
    status !== "failed"
  )
    throw invalid();
  const failure = failures.find((code) => code === error_code);
  if (
    ((status === "running" || status === "completed") && error_code !== null) ||
    (status === "completed" &&
      (!text.trim() || scope.some((project) => project.commit === null))) ||
    (status === "interrupted" && error_code !== "host_interrupted") ||
    (status === "failed" && !failure)
  )
    throw invalid();
  if (error_code === "project_unavailable") {
    if (
      !isProjectId(error_project_id) ||
      !scope.some((project) => project.project_id === error_project_id)
    )
      throw invalid();
  } else if (error_project_id != null) throw invalid();
  return {
    status,
    error_code: error_code === "host_interrupted" ? error_code : (failure ?? null),
    error_project_id: isProjectId(error_project_id) ? error_project_id : null,
  } as const;
}

export function parseTurn(value: unknown): PlanTurn {
  const invalid = () => new Error("Invalid Plan turn");
  if (
    !object(value) ||
    !isUuidV4(value.request_id) ||
    typeof value.user_text !== "string" ||
    !value.user_text.trim() ||
    typeof value.assistant_text !== "string"
  ) {
    throw invalid();
  }
  // Missing (not null) means an older v1 Host.
  const scope: unknown = value.project_scope === undefined ? [] : value.project_scope;
  if (
    !Array.isArray(scope) ||
    scope.length > scopeLimit ||
    !scope.every(isScope) ||
    new Set(scope.map((project) => project.project_id)).size !== scope.length
  )
    throw invalid();
  const explorationId = value.exploration_id ?? null;
  if (explorationId !== null && (!isUuidV4(explorationId) || scope.length === 0)) throw invalid();
  const selection = value.agent_selection;
  const operation = value.runtime_operation_id;
  if (operation !== undefined && !isUuidV4(operation)) throw invalid();
  const activity = value.activity;
  if (selection !== undefined && !isSelection(selection)) throw invalid();
  if (activity !== undefined && !isChatActivity(activity)) throw invalid();
  const { status, error_code, error_project_id } = parseLifecycle(
    value,
    value.assistant_text,
    scope,
  );
  return {
    request_id: value.request_id,
    ...(operation ? { runtime_operation_id: operation } : {}),
    exploration_id: explorationId,
    user_text: value.user_text,
    assistant_text: value.assistant_text,
    status,
    error_code,
    project_scope: scope,
    ...(activity ? { activity } : {}),
    ...(selection ? { agent_selection: selection } : {}),
    ...(error_project_id !== null ? { error_project_id } : {}),
  };
}

function requestSignal(signal: AbortSignal) {
  return AbortSignal.any([signal, AbortSignal.timeout(requestTimeoutMs)]);
}

export async function loadPlan(signal: AbortSignal): Promise<PlanSnapshot> {
  const response = await fetch(snapshotUrl, {
    cache: "no-store",
    redirect: "error",
    signal: requestSignal(signal),
  });
  if (response.status !== 200) throw new Error("Could not load Plan");
  const body: unknown = await response.json();
  if (!object(body) || !Array.isArray(body.turns)) {
    throw new Error("Invalid Plan snapshot");
  }
  const turns = body.turns.map(parseTurn);
  if (
    new Set(turns.map((turn) => turn.request_id)).size !== turns.length ||
    turns.some((turn, index) => turn.status === "running" && index !== turns.length - 1)
  ) {
    throw new Error("Invalid Plan history");
  }
  const models = body.models;
  if (models === undefined) return { turns, models: null };
  if (!object(models) || !isSelection(models.scoped) || !isSelection(models.unscoped))
    throw new Error("Invalid Plan model selections");
  return { turns, models: { scoped: models.scoped, unscoped: models.unscoped } };
}

export async function stopPlanTurn(id: string, signal: AbortSignal) {
  const response = await fetch(turnsUrl + "/" + encodeURIComponent(id) + "/stop", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: "{}",
    redirect: "error",
    signal: requestSignal(signal),
  });
  if (response.status !== 202) throw new Error("Could not stop Captain");
}

export async function submitTurn(input: Submission, signal: AbortSignal): Promise<SubmitResult> {
  const response = await fetch(turnsUrl, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    cache: "no-store",
    redirect: "error",
    body: JSON.stringify(input),
    signal: requestSignal(signal),
  });
  const body: unknown = await response.json();
  if (response.status === 200 || response.status === 202) {
    const turn = parseTurn(body);
    if (!sameTurn(input, turn) || (response.status === 202 && turn.status !== "running")) {
      throw new Error("Invalid Plan acceptance");
    }
    return { turn };
  }
  for (const [status, codes] of Object.entries(rejected)) {
    for (const code of codes) {
      if (response.status === Number(status) && object(body) && body.code === code) return { code };
    }
  }
  throw new Error("Unexpected Plan response");
}
