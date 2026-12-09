import { Schema } from "effect";
import { Tool, Toolkit } from "effect/ai";

import { MissionError } from "../../../mission/mission-service.ts";

/**
 * Mission-session toolkit: a **Mission** workspace owns its own lifecycle and
 * its worker DAG. Parameter shapes mirror `mcp/tools.ts` (`tasks`, `edges`,
 * `ownedPaths`, `outputSchemaJson`, `workflow`, ...) so existing harnesses keep
 * working unchanged.
 */

/** One `TaskSpecInput` as accepted by `transition_mission` / `manage_task`. */
const TaskSpec = Schema.Struct({
  description: Schema.String.pipe(
    Schema.annotate({
      description: "Markdown instruction this worker receives.",
    })
  ),
  harnessId: Schema.optional(Schema.String).pipe(
    Schema.annotate({
      description: "Optional harness override.",
    })
  ),
  key: Schema.String.pipe(
    Schema.annotate({
      description: "Unique task key referenced by edges.",
    })
  ),
  maxRetries: Schema.optional(Schema.Natural).pipe(
    Schema.annotate({
      description: "Attempts before circuit-break (default 2).",
    })
  ),
  outputSchemaJson: Schema.optional(Schema.String).pipe(
    Schema.annotate({
      description: "Optional JSON Schema for `complete_task` output.",
    })
  ),
  ownedPaths: Schema.optional(Schema.Array(Schema.String)).pipe(
    Schema.annotate({
      description: "Paths only this task may edit.",
    })
  ),
  role: Schema.optional(
    Schema.Literals(["contract", "worker", "wire", "verify"])
  ),
  title: Schema.String.pipe(
    Schema.annotate({ description: "Short title shown in the DAG." })
  ),
  todos: Schema.optional(Schema.Array(Schema.String)).pipe(
    Schema.annotate({
      description: "Ordered Todo steps (tracked via `update_todos`).",
    })
  ),
});

/** One `TaskEdgeInput` (`fromKey` must finish before `toKey` starts). */
const TaskEdge = Schema.Struct({
  fromKey: Schema.String,
  kind: Schema.optional(Schema.Literals(["depends_on", "contract_data"])),
  toKey: Schema.String,
});

const TransitionMission = Tool.make("transition_mission", {
  description:
    'Advance this Mission: `to: "build"` records `specSummary` (and optional `tasks`/`edges`) and pauses for Approve to Build; `to: "verify"` requests adversarial review; `to: "done"` records onboarding `summary` and pauses for confirmation.',
  failure: MissionError,
  parameters: Schema.Struct({
    branchName: Schema.optional(Schema.String).pipe(
      Schema.annotate({
        description: "Optional Mission branch rename (specifying only).",
      })
    ),
    commitMessage: Schema.optional(Schema.String).pipe(
      Schema.annotate({
        description: 'Commit message for onboarding `to: "done"`.',
      })
    ),
    edges: Schema.optional(Schema.Array(TaskEdge)).pipe(
      Schema.annotate({
        description:
          "Acyclic task dependencies (`fromKey` finishes before `toKey`).",
      })
    ),
    specSummary: Schema.optional(Schema.String).pipe(
      Schema.annotate({
        description: "Markdown implementation plan (rendered as Plan.md).",
      })
    ),
    summary: Schema.optional(Schema.String).pipe(
      Schema.annotate({
        description: 'Markdown setup summary for onboarding `to: "done"`.',
      })
    ),
    tasks: Schema.optional(Schema.Array(TaskSpec)).pipe(
      Schema.annotate({
        description: "Task DAG for `dag`/`max` build phases.",
      })
    ),
    to: Schema.Literals(["build", "verify", "done"]),
    workflow: Schema.optional(Schema.Literals(["full", "hotfix"])).pipe(
      Schema.annotate({
        description:
          'Workflow escalation while specifying (`"full"` | `"hotfix"`).',
      })
    ),
  }),
  success: Schema.Unknown,
});

const MessageWorker = Tool.make("message_worker", {
  description:
    'Message a worker running one orchestration task. Use `mode: "reply"` to answer a question it asked, or `mode: "steer"` to course-correct a worker that is stuck or drifting.',
  failure: MissionError,
  parameters: Schema.Struct({
    message: Schema.String.pipe(
      Schema.annotate({
        description: "What the worker should know or do next.",
      })
    ),
    mode: Schema.optional(Schema.Literals(["reply", "steer"])).pipe(
      Schema.annotate({
        description:
          'How the message reaches the worker: `"reply"` (default) or `"steer"`.',
      })
    ),
    taskId: Schema.String.pipe(
      Schema.annotate({
        description: "Orchestration task id (or key) to message.",
      })
    ),
  }),
  success: Schema.Unknown,
});

const ManageTask = Tool.make("manage_task", {
  description:
    "Manage one orchestration task: `cancel` stops it, `retry` re-runs it, and `split` replaces it with the `subtasks` you supply.",
  failure: MissionError,
  parameters: Schema.Struct({
    action: Schema.Literals(["cancel", "retry", "split"]),
    reason: Schema.optional(Schema.String).pipe(
      Schema.annotate({
        description:
          "Why you are managing this task (kept in the run history).",
      })
    ),
    subtasks: Schema.optional(Schema.Array(TaskSpec)).pipe(
      Schema.annotate({
        description: 'Replacement tasks for `action: "split"`.',
      })
    ),
    taskId: Schema.String.pipe(
      Schema.annotate({
        description: "Orchestration task id (or task key) to manage.",
      })
    ),
  }),
  success: Schema.Unknown,
});

const LaunchWorkers = Tool.make("launch_workers", {
  description:
    "Contract Freeze is done (Max Parallel · Contract-First): commit the frozen shared contracts on the Mission branch when uncommitted, then start the parallel Work Slices. Pass `contractSummary`, the `contractFiles` you froze, and optional refined `tasks`/`edges`.",
  failure: MissionError,
  parameters: Schema.Struct({
    contractFiles: Schema.optional(Schema.Array(Schema.String)).pipe(
      Schema.annotate({
        description: "Contract files you froze on this branch.",
      })
    ),
    contractSummary: Schema.String.pipe(
      Schema.annotate({
        description:
          "Markdown summary of the frozen schemas, DTOs, interfaces, and stubs.",
      })
    ),
    edges: Schema.optional(Schema.Array(TaskEdge)).pipe(
      Schema.annotate({
        description: "Refined dependencies; omit to reuse specify's DAG.",
      })
    ),
    tasks: Schema.optional(Schema.Array(TaskSpec)).pipe(
      Schema.annotate({
        description:
          "Refined slices with `ownedPaths`/`todos`; omit to reuse specify's DAG.",
      })
    ),
  }),
  success: Schema.Unknown,
});

const OrchestrationStatus = Tool.make("orchestration_status", {
  description:
    "Read the live orchestration run of this Mission: every task's status, the newest worker attempt per task (running / parked / failed / circuit-broken), and the latest run messages. Call this before steering, retrying, splitting, or cancelling a task.",
  failure: MissionError,
  parameters: Tool.EmptyParams,
  success: Schema.Unknown,
});

export const MissionToolkit = Toolkit.make(
  TransitionMission,
  LaunchWorkers,
  MessageWorker,
  ManageTask,
  OrchestrationStatus
);

export type MissionToolHandlers = Toolkit.HandlersFrom<
  Toolkit.Tools<typeof MissionToolkit>
>;
