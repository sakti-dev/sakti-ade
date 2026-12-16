import type { ChatTurnModel } from "~/domains/chat/model";
import type { WorkerSnapshot } from "./wire";

const failures: Record<string, string> = {
  auth_required: "Sign in to the Worker’s runtime to continue.",
  runtime_unavailable: "The Worker’s runtime is unavailable.",
  runtime_timeout: "The Worker timed out. Partial text was kept.",
  runtime_cancelled: "The Worker stopped. Partial text was kept.",
  host_interrupted: "The Host stopped during this reply. Partial text was kept.",
  reply_too_large: "The reply reached the output limit.",
};

export function workerTurns(chat: WorkerSnapshot): ChatTurnModel[] {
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
        author: "Worker",
        userText: message.text,
        reply: reply?.text ?? "",
        activity: reply?.activity,
        status: reply?.running
          ? "running"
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
      } satisfies ChatTurnModel,
    };
  });
  const standalone = chat.replies
    .filter((reply) => reply.message_sequence === null)
    .map((reply) => ({
      order: reply.generation,
      turn: {
        id: "reply:" + reply.generation,
        author: "Worker",
        userText: null,
        reply: reply.text,
        activity: reply.activity,
        status: reply.running ? "running" : reply.error_code ? "failed" : "completed",
        error: reply.error_code
          ? (failures[reply.error_code] ?? "The Worker could not finish this reply.")
          : undefined,
      } satisfies ChatTurnModel,
    }));
  return [...standalone, ...exchanges].sort((a, b) => a.order - b.order).map(({ turn }) => turn);
}
