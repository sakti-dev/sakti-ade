import type { ChatTurnModel } from "~/domains/chat/model";
import type { WorkerReply, WorkerSnapshot } from "./wire";

const failures: Record<string, string> = {
  auth_required: "Sign in to the Worker’s runtime to continue.",
  runtime_unavailable: "The Worker’s runtime is unavailable.",
  runtime_timeout: "The Worker timed out. Partial text was kept.",
  runtime_cancelled: "The Worker stopped. Partial text was kept.",
  user_cancelled: "Stopped by you. Partial text was kept.",
  unsupported_configuration: "The Worker could not use the requested model.",
  policy_unsupported: "The runtime could not confirm this model or session.",
  host_interrupted: "The Host stopped during this reply. Partial text was kept.",
  reply_too_large: "The reply reached the output limit.",
  dispatch_uncertain: "The Host could not confirm a safe point to resume this Worker.",
  reap_unconfirmed: "The Host could not confirm that the Worker process stopped.",
  dirty_worktree: "The Worker is paused with uncommitted changes in its worktree.",
};

export type WorkerTurn = ChatTurnModel & {
  workerGeneration: number | null;
  operationId?: string;
  modelChange?: WorkerReply["model_change"];
};

export function workerTurns(chat: WorkerSnapshot): WorkerTurn[] {
  const linked = new Map(
    chat.replies.flatMap((reply) =>
      reply.message_sequence === null ? [] : [[reply.message_sequence, reply] as const],
    ),
  );
  const exchanges = chat.messages.map((message) => {
    const candidate = linked.get(message.sequence);
    const reply = candidate?.generation === message.reply_generation ? candidate : undefined;
    const failed =
      message.status === "failed" ||
      message.status === "undelivered" ||
      message.status === "uncertain";
    return {
      order: reply?.generation ?? message.reply_generation ?? Infinity,
      turn: {
        id: "message:" + message.sequence,
        workerGeneration: reply?.generation ?? message.reply_generation,
        operationId: reply?.operation_id,
        author: "Worker",
        userText: message.text,
        reply: reply?.text ?? "",
        activity: reply?.activity,
        modelChange: reply?.model_change,
        status: reply?.running
          ? "running"
          : reply?.error_code === "user_cancelled"
            ? "cancelled"
            : failed || reply?.error_code
              ? "failed"
              : message.status === "queued"
                ? "queued"
                : message.status === "dispatching"
                  ? "running"
                  : "completed",
        error: reply?.error_code
          ? (failures[reply.error_code] ?? "The Worker could not finish this reply.")
          : failed
            ? "Delivery to the Worker could not be confirmed."
            : undefined,
      } satisfies WorkerTurn,
    };
  });
  const standalone = chat.replies
    .filter((reply) => reply.message_sequence === null)
    .map((reply) => ({
      order: reply.generation,
      turn: {
        id: "reply:" + reply.generation,
        workerGeneration: reply.generation,
        operationId: reply.operation_id,
        author: "Worker",
        userText: null,
        reply: reply.text,
        activity: reply.activity,
        modelChange: reply.model_change,
        status: reply.running
          ? "running"
          : reply.error_code === "user_cancelled"
            ? "cancelled"
            : reply.error_code
              ? "failed"
              : "completed",
        error: reply.error_code
          ? (failures[reply.error_code] ?? "The Worker could not finish this reply.")
          : undefined,
      } satisfies WorkerTurn,
    }));
  return [...standalone, ...exchanges].sort((a, b) => a.order - b.order).map(({ turn }) => turn);
}
