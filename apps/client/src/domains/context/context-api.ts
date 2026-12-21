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
