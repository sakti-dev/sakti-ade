import { cleanup, signal } from "nsh";
import type { AgentSelection } from "~/contracts/agent-selection";
import {
  loadPlan,
  sameAgentSelection,
  sameIds,
  sameTurn,
  stopPlanTurn,
  submitTurn,
  type PlanModels,
  type PlanTurn,
  type Submission,
} from "~/domains/captain/plan-api";

const pollMs = 500;
const maxBackoffMs = 8_000;

export type ConversationLink = "loading" | "online" | "reconnecting";

export type CaptainScope = {
  selectedIds: () => string[];
  isAvailable: () => boolean;
  refresh: () => Promise<void>;
};

export function useCaptainConversation(
  scope: CaptainScope,
  selectedAgent: () => AgentSelection | null,
) {
  const turns = signal<PlanTurn[]>([]);
  const models = signal<PlanModels | null>(null);
  const draft = signal("");
  const link = signal<ConversationLink>("loading");
  const sending = signal(false);
  const stopping = signal(false);
  const notice = signal("");
  let uncertain: Submission | undefined;
  let active: AbortController | undefined;
  const stopRequests = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let backoff = pollMs;
  let disposed = false;

  const activeTurn = () => turns().find((turn) => turn.status === "running");
  const running = () => !!activeTurn();
  const canQueue = () =>
    link() === "online" && !sending() && !!draft().trim() && scope.isAvailable();
  const canSend = () => !running() && canQueue();
  const canStop = () => link() === "online" && running() && !stopping();

  async function stop() {
    const target = activeTurn();
    if (!target || !canStop()) return;
    stopping.set(true);
    try {
      await stopPlanTurn(target.request_id, stopRequests.signal);
    } catch {
      if (!disposed)
        notice.set("Couldn’t confirm the stop request. Check the transcript and retry.");
    } finally {
      if (!disposed) {
        stopping.set(false);
        void refresh();
      }
    }
  }

  function clearTimer() {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
  }

  function schedule(delay: number) {
    clearTimer();
    if (!disposed) timer = setTimeout(() => void refresh(), delay);
  }

  function acknowledge(input: Submission) {
    uncertain = undefined;
    if (
      draft() === input.text &&
      sameIds(scope.selectedIds(), input.project_ids ?? []) &&
      sameAgentSelection(input.agent_selection, selectedAgent() ?? undefined)
    )
      draft.set("");
    notice.set("");
  }

  function applySnapshot(next: Awaited<ReturnType<typeof loadPlan>>) {
    turns.set(next.turns);
    models.set(next.models);
    const previous = uncertain;
    if (previous && next.turns.some((turn) => sameTurn(previous, turn))) {
      acknowledge(previous);
    }
    if (link() === "reconnecting") void scope.refresh();
    link.set("online");
    backoff = pollMs;
  }

  function reconnect() {
    link.set("reconnecting");
    schedule(backoff);
    backoff = Math.min(backoff * 2, maxBackoffMs);
  }

  async function refresh() {
    if (disposed || active) return;
    const controller = new AbortController();
    active = controller;
    try {
      const snapshot = await loadPlan(controller.signal);
      if (active !== controller) return;
      applySnapshot(snapshot);
      if (running()) schedule(pollMs);
    } catch {
      if (active === controller) reconnect();
    } finally {
      if (active === controller) active = undefined;
    }
  }

  const canRetryIndex = (turn: PlanTurn) =>
    link() === "online" &&
    !running() &&
    !sending() &&
    turn.error_code === "index_unavailable" &&
    turns().at(-1)?.request_id === turn.request_id;

  async function send(previous?: PlanTurn) {
    if (disposed || !(previous ? canRetryIndex(previous) : canSend())) return;
    active?.abort();
    const text = previous?.user_text ?? draft();
    const ids = previous
      ? previous.project_scope.map((project) => project.project_id)
      : scope.selectedIds();
    const selection = previous ? previous.agent_selection : (selectedAgent() ?? undefined);
    const retry =
      uncertain?.text === text &&
      sameIds(uncertain.project_ids ?? [], ids) &&
      sameAgentSelection(uncertain.agent_selection, selection)
        ? uncertain
        : undefined;
    const controller = new AbortController();
    active = controller;
    sending.set(true);
    clearTimer();
    let refreshAfter = false;
    try {
      if (uncertain) {
        const snapshot = await loadPlan(controller.signal);
        if (active !== controller) return;
        applySnapshot(snapshot);
        if ((retry && !uncertain) || running()) {
          if (running()) schedule(pollMs);
          return;
        }
        // An edit during reconciliation is a different submission.
        if (
          !previous &&
          (draft() !== text ||
            !sameIds(ids, scope.selectedIds()) ||
            !sameAgentSelection(selection, selectedAgent() ?? undefined))
        )
          return;
      }
      const input = retry ?? {
        request_id: crypto.randomUUID(),
        text,
        ...(ids.length ? { project_ids: ids } : {}),
        ...(selection ? { agent_selection: selection } : {}),
      };
      uncertain = input;
      const result = await submitTurn(input, controller.signal);
      if (active !== controller) return;
      if ("turn" in result) {
        const index = turns().findIndex((turn) => turn.request_id === result.turn.request_id);
        turns.set(
          index === -1
            ? [...turns(), result.turn]
            : turns().map((turn, i) => (i === index ? result.turn : turn)),
        );
        acknowledge(input);
        if (running()) schedule(pollMs);
      } else {
        switch (result.code) {
          case "turn_in_progress":
            notice.set("A reply is already in progress. Your draft is saved here.");
            refreshAfter = true;
            break;
          case "request_id_conflict":
            uncertain = undefined;
            notice.set(
              "That message ID was already used. Check the transcript before sending again.",
            );
            refreshAfter = true;
            break;
          case "request_too_large":
            uncertain = undefined;
            notice.set("Your message is too long. Shorten it to 8 KiB or less.");
            break;
          case "invalid_request":
            uncertain = undefined;
            notice.set("The Host rejected this message. Check your draft and try again.");
            break;
          case "unknown_project":
            uncertain = undefined;
            notice.set(
              "A selected Project is no longer registered. Update your selection before sending.",
            );
            void scope.refresh();
            break;
          case "agent_selection_unavailable":
            uncertain = undefined;
            notice.set(
              selection
                ? "This model or its options are unavailable for Captain. Choose another model or use the Host default."
                : "The Host default is unavailable for Captain. Choose a model here or update the default in Providers.",
            );
            break;
          case "store_unavailable":
            notice.set("Plan storage is temporarily unavailable. Your draft is saved here.");
            reconnect();
            break;
        }
      }
    } catch {
      if (active === controller) {
        notice.set("Couldn’t confirm delivery. Check the transcript before sending again.");
        reconnect();
      }
    } finally {
      if (active === controller) {
        active = undefined;
        sending.set(false);
        if (refreshAfter) void refresh();
      }
    }
  }

  cleanup(() => {
    disposed = true;
    clearTimer();
    const controller = active;
    active = undefined;
    controller?.abort();
    stopRequests.abort();
  });
  void refresh();
  const defaultSelection = () =>
    (scope.selectedIds().length ? models()?.scoped : models()?.unscoped) ?? null;
  return {
    turns,
    draft,
    link,
    sending,
    notice,
    running,
    canSend,
    canQueue,
    canStop,
    stop,
    canRetryIndex,
    send,
    defaultSelection,
    refresh,
  };
}
