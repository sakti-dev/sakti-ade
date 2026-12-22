import { cleanup, effect, signal, untracked } from "nsh";
import { nonblank, sameSelection } from "~/domains/mission/wire";
import type { AgentSelection } from "~/contracts/agent-selection";
import {
  dismissWorkerApprovals,
  loadTranscript,
  WorkerChatError,
  writeChat,
  type WorkerWrite,
} from "./api";
import { workerTurns } from "./turns";
import type { WorkerSnapshot, WorkerTarget } from "./wire";

const rejections: Record<string, string> = {
  stale_attempt: "This Worker attempt is no longer current.",
  chat_closed: "This Worker chat is closed.",
  queue_full: "The Worker’s queue is full. Wait for a reply before sending.",
  invalid_request: "The Host rejected this request.",
  idempotency_conflict: "This request could not be confirmed. Reload the conversation.",
  stale_state: "This Worker changed. Check its current status before trying again.",
  unsupported_worker_model: "This Worker cannot use the selected model.",
  worker_switch_blocked: "Wait for the queued messages to finish before handing off.",
};

export function useWorkerConversation(
  target: WorkerTarget,
  visible: () => boolean,
  current: () => boolean,
) {
  const owner = new AbortController();
  const data = signal<WorkerSnapshot | null>(null);
  const draft = signal("");
  const notice = signal("");
  const approvalIssue = signal("");
  const pending = signal(false);
  const uncertain = signal<WorkerWrite | null>(null);
  const finished = signal(false);
  const fresh = signal(false);
  let timer: ReturnType<typeof setTimeout> | undefined;
  let reading = false;
  let generation = 0;
  const available = () =>
    !!data()?.can_send && fresh() && current() && !finished() && !pending() && !uncertain();

  cleanup(() => {
    clearTimeout(timer);
    owner.abort();
  });

  function schedule() {
    clearTimeout(timer);
    if (visible() && !owner.signal.aborted) timer = setTimeout(() => void refresh(), 1400);
  }

  function settle(op: WorkerWrite) {
    uncertain.set(null);
    if (op.kind === "finish") finished.set(true);
    else if (op.kind === "message" && draft().trim() === op.text) draft.set("");
    notice.set("");
    if (op.kind === "message" && op.dismissApprovals?.length) {
      void dismissWorkerApprovals(op.dismissApprovals, owner.signal).catch(() => {
        if (!owner.signal.aborted)
          approvalIssue.set("Message queued. Could not dismiss the permission request.");
      });
    }
  }

  async function refresh() {
    if (!visible() || reading || pending() || owner.signal.aborted) return;
    clearTimeout(timer);
    reading = true;
    const ticket = ++generation;
    try {
      const next = await loadTranscript(target, owner.signal);
      if (owner.signal.aborted || ticket !== generation) return;
      data.set(next);
      fresh.set(true);
      if (next.chat_state === "closing" || next.chat_state === "closed") finished.set(true);
      const op = uncertain();
      if (
        op?.kind === "message" &&
        next.messages.some(
          (message) =>
            message.request_id === op.requestId &&
            message.text === op.text &&
            (!op.selection || sameSelection(message.selection ?? null, op.selection)),
        )
      )
        settle(op);
      else if (op?.kind === "finish" && finished()) settle(op);
      else if (!op) notice.set("");
    } catch {
      if (!owner.signal.aborted && ticket === generation) {
        fresh.set(false);
        if (!uncertain())
          notice.set("Could not refresh Worker chat. The last transcript is still available.");
      }
    } finally {
      reading = false;
      schedule();
    }
  }

  async function submit(op: WorkerWrite) {
    if (owner.signal.aborted || pending() || (!current() && uncertain() !== op)) return;
    clearTimeout(timer);
    ++generation;
    pending.set(true);
    approvalIssue.set("");
    try {
      await writeChat(target, op, owner.signal);
      if (!owner.signal.aborted) settle(op);
    } catch (error) {
      if (owner.signal.aborted) return;
      if (error instanceof WorkerChatError) {
        uncertain.set(null);
        fresh.set(false);
        notice.set(rejections[error.code] ?? "The Host refused the Worker request.");
      } else {
        uncertain.set(op);
        notice.set("Request not confirmed. Check the transcript or retry the same request.");
      }
    } finally {
      if (!owner.signal.aborted) {
        pending.set(false);
        if (reading) schedule();
        else void refresh();
      }
    }
  }

  effect(() => {
    if (visible()) untracked(() => void refresh());
    else clearTimeout(timer);
  });

  return {
    data,
    draft,
    notice: () => notice() || approvalIssue(),
    pending,
    uncertain,
    finished,
    turns: () => {
      const snapshot = data();
      return snapshot ? workerTurns(snapshot) : [];
    },
    showComposer: () =>
      current() &&
      !finished() &&
      (!!data()?.can_send || data()?.chat_state === "open" || !!uncertain()),
    canSend: () => available() && nonblank(draft().trim(), 8192) && !draft().includes("\0"),
    canFinish: () => available() && data()?.chat_state === "open",
    canStop: () =>
      current() && fresh() && !!data()?.user_control?.can_stop && !pending() && !uncertain(),
    canResume: () =>
      current() && fresh() && !!data()?.user_control?.can_resume && !pending() && !uncertain(),
    refresh,
    send(selection?: AgentSelection, dismissApprovals?: readonly string[]) {
      if (available() && nonblank(draft().trim(), 8192) && !draft().includes("\0"))
        return submit({
          kind: "message",
          requestId: crypto.randomUUID(),
          text: draft().trim(),
          selection,
          dismissApprovals,
        });
    },
    finish() {
      if (available() && data()?.chat_state === "open")
        return submit({ kind: "finish", requestId: crypto.randomUUID() });
    },
    control(kind: "stop" | "resume" | "help") {
      const capability = data()?.user_control;
      if (
        current() &&
        fresh() &&
        !uncertain() &&
        (kind === "stop"
          ? capability?.can_stop
          : kind === "resume"
            ? capability?.can_resume
            : capability?.can_request_help)
      ) {
        return submit({ kind, requestId: crypto.randomUUID() });
      }
    },
    retry() {
      const op = uncertain();
      if (op) return submit(op);
    },
  };
}
