import { Schema } from "effect";
import { Tool, Toolkit } from "effect/ai";

import { MissionError } from "../../../mission/mission-service.ts";

/**
 * Worker-session toolkit: a **worker** workspace implements one orchestration
 * task and reports to its Mission leader. Parameter shapes mirror
 * `mcp/tools.ts` (`kind`, `message`, `summary`, `outputJson`).
 */

const MessageLeader = Tool.make("message_leader", {
  description:
    "Report to the Mission leader: ask a `question`, report `progress`, or flag that you are `stuck`. The leader replies with `message_worker`.",
  failure: MissionError,
  parameters: Schema.Struct({
    kind: Schema.Literals(["question", "stuck", "progress"]),
    message: Schema.String.pipe(
      Schema.annotate({
        description: "Concise Markdown message for the leader.",
      })
    ),
  }),
  success: Schema.Unknown,
});

const CompleteTask = Tool.make("complete_task", {
  description:
    "Finish this worker's task. Commit your changes first; the leader merges your branch and starts downstream tasks.",
  failure: MissionError,
  parameters: Schema.Struct({
    outputJson: Schema.optional(
      Schema.Record(Schema.String, Schema.Unknown)
    ).pipe(
      Schema.annotate({
        description:
          "Structured output matching the task's `outputSchemaJson`, when it declares one.",
      })
    ),
    summary: Schema.String.pipe(
      Schema.annotate({
        description:
          "Concrete Markdown summary of what you changed and how you verified it.",
      })
    ),
  }),
  success: Schema.Unknown,
});

export const WorkerToolkit = Toolkit.make(MessageLeader, CompleteTask);

export type WorkerToolHandlers = Toolkit.HandlersFrom<
  Toolkit.Tools<typeof WorkerToolkit>
>;
