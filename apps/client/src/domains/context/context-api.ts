import type { AgentConfiguration } from "~/contracts/agent-selection";
import { isConfiguration } from "~/domains/agents/api";
import { record } from "~/domains/mission/wire";
import { hostOrigin } from "~/shared/host/host-connection";

type JsonRecord = Record<string, unknown>;

export type ContextCapture = {
  captured_ms: number;
  instruction_delivery?: string | null;
  instruction_refresh_reason?: string | null;
  session_transition?: string | null;
  selection: AgentConfiguration;
  effective_model: string | null;
  host_instructions: string | null;
  adapter_input: unknown;
  usage: JsonRecord | null;
};

export type ContextTool = JsonRecord & {
  id: number;
  name: string;
  started_ms: number;
  status: string;
};

export type OperationContext = {
  capture: ContextCapture | null;
  transcript: JsonRecord | null;
  tools: ContextTool[];
  next: number | null;
};

const base = hostOrigin + "/v1/conversation-context/";

async function read(path: string, signal: AbortSignal): Promise<JsonRecord | null> {
  const response = await fetch(base + path, {
    cache: "no-store",
    redirect: "error",
    signal: AbortSignal.any([signal, AbortSignal.timeout(5000)]),
  });
  if (response.status === 404) return null;
  if (!response.ok) throw new Error("Context unavailable");
  const value: unknown = await response.json();
  if (!record(value)) throw new Error("Invalid context response");
  return value;
}

function positiveInteger(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value > 0;
}

function isTool(value: unknown): value is ContextTool {
  return (
    record(value) &&
    positiveInteger(value.id) &&
    positiveInteger(value.started_ms) &&
    typeof value.name === "string" &&
    typeof value.status === "string"
  );
}

function isCapture(value: unknown): value is ContextCapture {
  return (
    record(value) &&
    positiveInteger(value.captured_ms) &&
    [value.instruction_delivery, value.instruction_refresh_reason, value.session_transition].every(
      (field) => field == null || typeof field === "string",
    ) &&
    isConfiguration(value.selection) &&
    (value.effective_model === null || typeof value.effective_model === "string") &&
    (value.host_instructions === null || typeof value.host_instructions === "string") &&
    (value.usage === null || record(value.usage)) &&
    "adapter_input" in value
  );
}

export async function loadOperation(
  id: string,
  signal: AbortSignal,
  after = 0,
): Promise<OperationContext | null> {
  const value = await read(encodeURIComponent(id) + (after ? "?after_tool=" + after : ""), signal);
  if (!value) return null;
  const {
    prepared_input: capture,
    transcript,
    sakti_tool_calls: tools,
    next_after_tool: next,
  } = value;
  if (
    value.operation_id !== id ||
    (capture !== null && !isCapture(capture)) ||
    (transcript !== null && !record(transcript)) ||
    !Array.isArray(tools) ||
    !tools.every(isTool) ||
    tools.some((tool, index) => tool.id <= (tools[index - 1]?.id ?? after)) ||
    (next !== null && (!positiveInteger(next) || next !== tools.at(-1)?.id))
  ) {
    throw new Error("Invalid operation context");
  }
  return { capture, transcript, tools, next };
}

export async function loadWorkerOperations(attempt: string, signal: AbortSignal) {
  const operations = new Map<number, string>();
  let after = 0;
  while (true) {
    const value = await read(
      "workers/" + encodeURIComponent(attempt) + "?after_generation=" + after,
      signal,
    );
    if (!value) return operations;
    if (!Array.isArray(value.operations)) throw new Error("Invalid Worker operations");
    let latest = after;
    for (const operation of value.operations) {
      if (
        !record(operation) ||
        !positiveInteger(operation.generation) ||
        operation.generation <= latest ||
        typeof operation.operation_id !== "string"
      ) {
        throw new Error("Invalid Worker operation");
      }
      latest = operation.generation;
      operations.set(latest, operation.operation_id);
    }
    const next = value.next_after_generation;
    if (next === null) return operations;
    if (latest <= after || next !== latest) throw new Error("Invalid Worker context cursor");
    after = latest;
  }
}

export type RawRuntime = "pi" | "codex" | "mistral-vibe";
type RawDirection = "host_to_runtime" | "runtime_to_host" | "codemode_to_host" | "host_to_codemode";
type RawKind =
  | "prompt" | "assistant_delta" | "tool_call" | "tool_result" | "permission"
  | "turn_end" | "runtime_event" | "capture_gap";

export type RawEvent = {
  seq: number;
  observed_ms: number;
  channel: "adapter" | "codemode";
  direction: RawDirection | null;
  kind: RawKind;
  label: string;
  script_id: string | null;
  call_id: string | null;
  payload: unknown;
  redacted: boolean;
  truncated: boolean;
};

export type RawTimelinePage = {
  operation_id: string;
  runtime: RawRuntime | null;
  capture_status: "recorded" | "not_recorded" | "unsupported";
  events: RawEvent[];
  next_after: number | null;
};

// The raw contract accepts UUID operation IDs, not display turn IDs or paths.
// Other Host APIs restrict recovery identities to v4; that is not this read API.
export function isOperationId(value: unknown): value is string {
  return typeof value === "string" && value.length === 36 &&
    /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(value);
}

function isRawEvent(value: unknown): value is RawEvent {
  if (!record(value)) return false;
  return positiveInteger(value.seq) && positiveInteger(value.observed_ms) &&
    (value.channel === "adapter" || value.channel === "codemode") &&
    (value.direction === "host_to_runtime" || value.direction === "runtime_to_host" ||
      value.direction === "codemode_to_host" || value.direction === "host_to_codemode" ||
      (value.direction === null && value.kind === "capture_gap")) &&
    (value.kind === "prompt" || value.kind === "assistant_delta" || value.kind === "tool_call" ||
      value.kind === "tool_result" || value.kind === "permission" || value.kind === "turn_end" ||
      value.kind === "runtime_event" || value.kind === "capture_gap") &&
    typeof value.label === "string" &&
    (value.script_id === null || typeof value.script_id === "string") &&
    (value.call_id === null || typeof value.call_id === "string") &&
    Object.prototype.hasOwnProperty.call(value, "payload") && value.payload !== undefined &&
    typeof value.redacted === "boolean" && typeof value.truncated === "boolean";
}

export function decodeRawPage(id: string, after: number, value: unknown): RawTimelinePage {
  if (!isOperationId(id) || !Number.isSafeInteger(after) || after < 0 ||
    !record(value) || value.operation_id !== id) throw new Error("Invalid raw operation");
  const { runtime, capture_status, events, next_after } = value;
  if ((runtime !== null && runtime !== "pi" && runtime !== "codex" && runtime !== "mistral-vibe") ||
    (capture_status !== "recorded" && capture_status !== "not_recorded" && capture_status !== "unsupported") ||
    !Array.isArray(events) || events.length > 32 || !events.every(isRawEvent) ||
    events.some((event, index) => event.seq <= (events[index - 1]?.seq ?? after)) ||
    (next_after !== null && (!positiveInteger(next_after) || next_after !== events.at(-1)?.seq)) ||
    (capture_status !== "recorded" && (events.length !== 0 || next_after !== null))) {
    throw new Error("Invalid raw message page");
  }
  return { operation_id: id, runtime, capture_status, events, next_after };
}

export async function loadRawPage(id: string, signal: AbortSignal, after = 0): Promise<RawTimelinePage | null> {
  if (!isOperationId(id) || !Number.isSafeInteger(after) || after < 0) throw new Error("Invalid raw request");
  const value = await read(encodeURIComponent(id) + "/raw?after=" + after, signal);
  return value === null ? null : decodeRawPage(id, after, value);
}
