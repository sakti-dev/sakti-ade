import { hostOrigin } from "./host-connection";

const snapshotUrl = hostOrigin + "/v1/plan";
const turnsUrl = snapshotUrl + "/turns";
const requestTimeoutMs = 5_000;

const failures = [
  "harness_unavailable", "harness_auth_required", "harness_failed",
  "harness_timeout", "reply_too_large",
] as const;
type HarnessFailure = typeof failures[number];
type Failure = HarnessFailure | "host_interrupted";

export interface PlanTurn {
  request_id: string;
  user_text: string;
  assistant_text: string;
  status: "running" | "completed" | "failed" | "interrupted";
  error_code: Failure | null;
}

export interface Submission {
  request_id: string;
  text: string;
}

const rejected = {
  400: ["invalid_request"],
  413: ["request_too_large"],
  409: ["request_id_conflict", "turn_in_progress"],
  503: ["store_unavailable"],
} as const;

type HttpError = typeof rejected[keyof typeof rejected][number];
type SubmitResult = { turn: PlanTurn } | { code: HttpError };

const uuidV4 = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;

function object(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === "object" && !Array.isArray(value);
}

function isTurn(value: unknown): value is PlanTurn {
  if (
    !object(value) || typeof value.request_id !== "string" || !uuidV4.test(value.request_id) ||
    typeof value.user_text !== "string" || !value.user_text.trim() ||
    typeof value.assistant_text !== "string"
  ) return false;
  const { status, error_code } = value;
  if (status === "running") return error_code === null;
  if (status === "completed") return error_code === null && !!value.assistant_text.trim();
  if (status === "interrupted") return error_code === "host_interrupted";
  return status === "failed" && failures.some((code) => code === error_code);
}

function requestSignal(signal: AbortSignal) {
  return AbortSignal.any([signal, AbortSignal.timeout(requestTimeoutMs)]);
}

export async function loadPlan(signal: AbortSignal): Promise<PlanTurn[]> {
  const response = await fetch(snapshotUrl, {
    cache: "no-store", redirect: "error", signal: requestSignal(signal),
  });
  if (response.status !== 200) throw new Error("Could not load Plan");
  const body: unknown = await response.json();
  if (!object(body) || !Array.isArray(body.turns) || !body.turns.every(isTurn)) {
    throw new Error("Invalid Plan snapshot");
  }
  const turns = body.turns;
  if (new Set(turns.map((turn) => turn.request_id)).size !== turns.length ||
      turns.some((turn, index) => turn.status === "running" && index !== turns.length - 1)) {
    throw new Error("Invalid Plan history");
  }
  return turns;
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
    if (!isTurn(body) || body.request_id !== input.request_id || body.user_text !== input.text ||
        (response.status === 202 && body.status !== "running")) {
      throw new Error("Invalid Plan acceptance");
    }
    return { turn: body };
  }
  for (const [status, codes] of Object.entries(rejected)) {
    for (const code of codes) {
      if (response.status === Number(status) && object(body) && body.code === code) return { code };
    }
  }
  throw new Error("Unexpected Plan response");
}
