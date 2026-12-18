import { computed, resource } from "nsh";
import type { AgentSelection } from "~/contracts/agent-selection";
import type { ChatActivity } from "~/contracts/chat";
import { record } from "~/domains/mission/wire";
import type { ContextSession } from "./ContextPane";
import { loadOperation, loadWorkerOperations } from "./context-api";

export type ContextTurn = {
  id: string;
  workerGeneration?: number | null;
  userText: string | null;
  reply: string;
  status: string;
  activity?: ChatActivity;
  selection?: AgentSelection;
};

export function useOperationContext(
  operation: () => string | undefined,
  status: () => string | undefined,
  enabled: () => boolean,
) {
  const source = computed(() => {
    const id = operation();
    return enabled() && id ? id + ":" + (status() ?? "") : undefined;
  });
  return resource(source, async (key, { signal }) => {
    const id = key.split(":")[0]!;
    return { id, value: await loadOperation(id, signal) };
  });
}

function useConversationContext(
  turns: () => readonly ContextTurn[],
  workerAttempt: () => string | undefined,
  enabled: () => boolean,
) {
  const source = computed(() => {
    if (!enabled()) return undefined;
    const attempt = workerAttempt();
    if (!attempt) return undefined;
    const generation = turns().reduce((max, turn) => Math.max(max, turn.workerGeneration ?? 0), 0);
    return attempt + ":" + generation;
  });
  const operations = resource(source, async (key, { signal }) => {
    const attempt = key.split(":")[0]!;
    return { attempt, byGeneration: await loadWorkerOperations(attempt, signal) };
  });
  function operationFor(turn: ContextTurn) {
    const attempt = workerAttempt();
    if (!attempt) return turn.id;
    const data = operations();
    return data?.attempt === attempt && turn.workerGeneration
      ? data.byGeneration.get(turn.workerGeneration)
      : undefined;
  }
  return { operationFor, workerLoading: operations.loading, workerError: operations.error };
}

export function useContextSnapshot(
  session: () => ContextSession | undefined,
  enabled: () => boolean,
) {
  const turns = () => session()?.turns ?? [];
  const conversation = useConversationContext(turns, () => session()?.workerAttempt, enabled);
  const latest = computed(() =>
    turns().reduce<ContextTurn | undefined>(
      (previous, turn) => (conversation.operationFor(turn) ? turn : previous),
      undefined,
    ),
  );
  const operationId = () => {
    const turn = latest();
    return turn ? conversation.operationFor(turn) : undefined;
  };
  const operation = useOperationContext(operationId, () => latest()?.status, enabled);
  const capture = () => {
    const result = operation();
    return result?.id === operationId() ? result?.value?.capture : undefined;
  };
  const usage = computed(() => {
    const telemetry = capture()?.usage;
    const last = record(telemetry?.last) ? telemetry.last : undefined;
    const consumed = telemetry?.used_tokens ?? last?.totalTokens;
    const capacity = telemetry?.context_limit;
    const used =
      typeof consumed === "number" && Number.isFinite(consumed) && consumed >= 0
        ? consumed
        : undefined;
    const limit =
      typeof capacity === "number" && Number.isFinite(capacity) && capacity > 0
        ? capacity
        : undefined;
    return {
      used,
      limit,
      ratio: used !== undefined && limit !== undefined ? used / limit : undefined,
    };
  });
  return {
    latest,
    capture,
    usage,
    operationFor: conversation.operationFor,
    loading: () => operation.loading() || conversation.workerLoading(),
    error: () => operation.error() || conversation.workerError(),
  };
}
