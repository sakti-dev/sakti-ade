import type { ExploreRun } from "~/contracts/chat";
import type { StreamFrame } from "./stream-wire";

type SubagentTurn = {
  id: string;
  task: string;
  reply: string;
  status: ExploreRun["status"];
  error?: string;
  errorDetail?: string;
  frames?: readonly StreamFrame[];
};

export function subagentTurns(
  run: ExploreRun,
  stream: ReadonlyMap<string, readonly StreamFrame[]>,
): SubagentTurn[] {
  const entries = Array.from(stream).sort(([, a], [, b]) => (a[0]?.seq ?? 0) - (b[0]?.seq ?? 0));
  if (entries.length === 0) {
    return [
      { id: run.id, task: run.task, reply: run.reply, status: run.status, frames: undefined },
    ];
  }

  return entries.map(([id, frames], index) => {
    const end = frames.findLast((frame) => frame.event.type === "turn_finished")?.event;
    const last = index === entries.length - 1;
    let status: ExploreRun["status"] = last ? run.status : "interrupted";
    if (end?.type === "turn_finished") {
      if (end.status === "completed") status = "completed";
      else if (end.status === "cancelled" || end.status === "interrupted") status = "interrupted";
      else status = "failed";
    }
    return {
      id,
      frames,
      errorDetail: end?.type === "turn_finished" ? (end.error_detail ?? undefined) : undefined,
      error:
        end?.type === "turn_finished" && end.error === "subscription_inactive"
          ? "The selected provider subscription is inactive or expired. Check your subscription or choose another provider and model."
          : undefined,
      status,
      task: index === 0 ? run.task : "",
      reply: last ? run.reply : "",
    };
  });
}
