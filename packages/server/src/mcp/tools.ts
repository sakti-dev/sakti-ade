import type { McpWorkspaceKind } from "../mission/mission-service.ts";

/**
 * Built-in `/mcp` tool catalog. Tools are scoped strictly by the calling
 * workspace's role: a **Plan** session may only delegate (create/list/get
 * Missions), a **Mission** session owns its lifecycle and its worker DAG, and
 * a **worker** session reports to its leader. Any other tool name is rejected
 * before it reaches the executor.
 */

export interface McpToolDefinition {
  readonly name: string;
  readonly description: string;
  readonly inputSchema: {
    readonly type: "object";
    readonly properties: Record<string, unknown>;
    readonly required?: readonly string[];
    readonly additionalProperties?: boolean;
  };
}

/** One `TaskSpecInput` as accepted by `transition_mission` / `manage_task`. */
const taskSpecProperties: Record<string, unknown> = {
  description: {
    description: "Markdown instruction this worker receives.",
    type: "string",
  },
  harnessId: {
    description: "Optional harness override.",
    type: "string",
  },
  key: { description: "Unique task key referenced by edges.", type: "string" },
  maxRetries: {
    description: "Attempts before circuit-break (default 2).",
    type: "integer",
  },
  outputSchemaJson: {
    description: "Optional JSON Schema for `complete_task` output.",
    type: "string",
  },
  ownedPaths: {
    description: "Paths only this task may edit.",
    items: { type: "string" },
    type: "array",
  },
  role: { enum: ["contract", "worker", "wire", "verify"], type: "string" },
  title: { description: "Short task title shown in the DAG.", type: "string" },
  todos: {
    description:
      "Ordered Todo steps the worker's checklist starts from, rendered into its prompt and tracked with `update_todos`.",
    items: { type: "string" },
    type: "array",
  },
};

/** One `TaskEdgeInput` (`fromKey` must finish before `toKey` starts). */
const taskEdgeProperties: Record<string, unknown> = {
  fromKey: { type: "string" },
  kind: { enum: ["depends_on", "contract_data"], type: "string" },
  toKey: { type: "string" },
};

const createMissionTool: McpToolDefinition = {
  description:
    "Propose a new Mission for user confirmation (stages an Approve Mission gate on Plan; worktree allocation and the Specify turn start once the user approves). Use this instead of doing the implementation yourself.",
  inputSchema: {
    additionalProperties: false,
    properties: {
      goal: {
        description:
          "Structured Markdown brief for the Mission (use headings/bullets for Scope, Acceptance Criteria, and Constraints; rendered as Proposal.md).",
        type: "string",
      },
      harnessId: {
        description: "Optional harness override for this Mission.",
        type: "string",
      },
      name: {
        description: "Short human-readable Mission name (used for its branch).",
        type: "string",
      },
      workflow: {
        description:
          'Mission workflow tier: "full" (interactive spec/design for behavior or cross-cutting changes) or "hotfix" (autonomous fast path for clear bug fixes or small improvements without behavior/spec changes). Defaults to "full".',
        enum: ["full", "hotfix"],
        type: "string",
      },
    },
    required: ["name", "goal"],
    type: "object",
  },
  name: "create_mission",
};

const listMissionsTool: McpToolDefinition = {
  description: "List this project's Missions with their status and phase.",
  inputSchema: {
    additionalProperties: false,
    properties: {},
    type: "object",
  },
  name: "list_missions",
};

const getMissionTool: McpToolDefinition = {
  description: "Read one Mission by id (status, phase, branch, summary).",
  inputSchema: {
    additionalProperties: false,
    properties: {
      missionId: { description: "Mission workspace id.", type: "string" },
    },
    required: ["missionId"],
    type: "object",
  },
  name: "get_mission",
};

const transitionMissionTool: McpToolDefinition = {
  description:
    'Advance this Mission. `to: "build"` records your spec summary (plus an optional `tasks`/`edges` DAG for `dag` and `max` modes) and pauses for the user\'s Approve to Build gate; `to: "verify"` requests a fresh adversarial review of the branch diff; `to: "done"` completes an onboarding Mission once `.agents/scripts.json`, `AGENTS.md`, and git setup are in place.',
  inputSchema: {
    additionalProperties: false,
    properties: {
      branchName: {
        description:
          "Optional safe rename of the Mission branch (only honored while still specifying).",
        type: "string",
      },
      edges: {
        description:
          "Task dependencies: `fromKey` must finish before `toKey` starts. The DAG must be acyclic.",
        items: { additionalProperties: false, properties: taskEdgeProperties, type: "object" },
        type: "array",
      },
      specSummary: {
        description:
          "Concrete Markdown implementation plan produced by specify (rendered as Plan.md in the UI).",
        type: "string",
      },
      summary: {
        description:
          'Concise Markdown summary of the workspace setup and skill preferences when completing an onboarding Mission (`to: "done"`).',
        type: "string",
      },
      tasks: {
        description:
          "Task DAG for this Mission's build phase (required for `dag`/`max` modes, ignored by `seq`).",
        items: { additionalProperties: false, properties: taskSpecProperties, type: "object" },
        type: "array",
      },
      to: { enum: ["build", "verify", "done"], type: "string" },
      workflow: {
        description:
          'Optional workflow escalation while still specifying (`"full"` | `"hotfix"`), e.g. promoting a `hotfix` Mission to `"full"` when a spec/behavior change is discovered.',
        enum: ["full", "hotfix"],
        type: "string",
      },
    },
    required: ["to"],
    type: "object",
  },
  name: "transition_mission",
};

const launchWorkersTool: McpToolDefinition = {
  description:
    "Contract Freeze is done (Max Parallel · Contract-First): commit the frozen shared contracts on the Mission branch when uncommitted, then start the parallel Work Slices. Pass `contractSummary`, the `contractFiles` you froze, and optional refined `tasks`/`edges`.",
  inputSchema: {
    additionalProperties: false,
    properties: {
      contractFiles: {
        description: "Contract files you froze on this branch.",
        items: { type: "string" },
        type: "array",
      },
      contractSummary: {
        description:
          "Markdown summary of the frozen schemas, DTOs, interfaces, and stubs.",
        type: "string",
      },
      edges: {
        description: "Refined dependencies; omit to reuse specify's DAG.",
        items: { additionalProperties: false, properties: taskEdgeProperties, type: "object" },
        type: "array",
      },
      tasks: {
        description: "Refined slices with `ownedPaths`/`todos`; omit to reuse specify's DAG.",
        items: { additionalProperties: false, properties: taskSpecProperties, type: "object" },
        type: "array",
      },
    },
    required: ["contractSummary"],
    type: "object",
  },
  name: "launch_workers",
};

const messageWorkerTool: McpToolDefinition = {
  description:
    'Message a worker running one orchestration task. Use `mode: "reply"` to answer a question it asked, or `mode: "steer"` to course-correct a worker that is stuck or drifting.',
  inputSchema: {
    additionalProperties: false,
    properties: {
      message: { description: "What the worker should know or do next.", type: "string" },
      mode: {
        description: 'How the message reaches the worker: `"reply"` (default) or `"steer"`.',
        enum: ["reply", "steer"],
        type: "string",
      },
      taskId: { description: "Orchestration task id (or key) to message.", type: "string" },
    },
    required: ["taskId", "message"],
    type: "object",
  },
  name: "message_worker",
};

const manageTaskTool: McpToolDefinition = {
  description:
    'Manage one orchestration task: `cancel` stops it, `retry` re-runs it, and `split` replaces it with the `subtasks` you supply.',
  inputSchema: {
    additionalProperties: false,
    properties: {
      action: { enum: ["cancel", "retry", "split"], type: "string" },
      reason: {
        description: "Why you are managing this task (kept in the run history).",
        type: "string",
      },
      subtasks: {
        description: 'Replacement tasks for `action: "split"`.',
        items: { additionalProperties: false, properties: taskSpecProperties, type: "object" },
        type: "array",
      },
      taskId: { description: "Orchestration task id (or task key) to manage.", type: "string" },
    },
    required: ["taskId", "action"],
    type: "object",
  },
  name: "manage_task",
};

const messageLeaderTool: McpToolDefinition = {
  description:
    'Report to the Mission leader: ask a `question`, report `progress`, or flag that you are `stuck`. The leader replies with `message_worker`.',
  inputSchema: {
    additionalProperties: false,
    properties: {
      kind: { enum: ["question", "stuck", "progress"], type: "string" },
      message: { description: "Concise Markdown message for the leader.", type: "string" },
    },
    required: ["kind", "message"],
    type: "object",
  },
  name: "message_leader",
};

const completeTaskTool: McpToolDefinition = {
  description:
    "Finish this worker's task. Commit your changes first; the leader merges your branch and starts downstream tasks.",
  inputSchema: {
    additionalProperties: false,
    properties: {
      outputJson: {
        additionalProperties: true,
        description:
          "Structured output matching the task's `outputSchemaJson`, when it declares one.",
        type: "object",
      },
      summary: {
        description: "Concrete Markdown summary of what you changed and how you verified it.",
        type: "string",
      },
    },
    required: ["summary"],
    type: "object",
  },
  name: "complete_task",
};

const updateTodosTool: McpToolDefinition = {
  description:
    "Replace this Work Slice's ordered Todos checklist. Mark each step `pending`, `in_progress` (one at a time), or `completed` so the Orchestrator shows live progress; unfinished Todos never block `complete_task`.",
  inputSchema: {
    additionalProperties: false,
    properties: {
      todos: {
        description: "The full checklist after this update; it replaces the previous list.",
        items: {
          additionalProperties: false,
          properties: {
            content: {
              description: "One concrete step of this slice, in the order it should run.",
              type: "string",
            },
            status: { enum: ["pending", "in_progress", "completed"], type: "string" },
          },
          required: ["content", "status"],
          type: "object",
        },
        type: "array",
      },
    },
    required: ["todos"],
    type: "object",
  },
  name: "update_todos",
};

const exploreTool: McpToolDefinition = {
  description:
    "Launch a read-only explore subagent (using the active Profile's build model with automatic CodeDB indexing) to investigate a question in the workspace or an external directory (e.g. `/tmp/repo`) and return a concise summary.",
  inputSchema: {
    additionalProperties: false,
    properties: {
      cwd: {
        description:
          "Optional directory path to explore (defaults to the active workspace directory; use for cloned external repos like `/tmp/t3code`).",
        type: "string",
      },
      task: {
        description:
          "Clear research question or investigation brief for the explore subagent, including what to return.",
        type: "string",
      },
    },
    required: ["task"],
    type: "object",
  },
  name: "explore",
};

export const PLAN_TOOLS: readonly McpToolDefinition[] = [
  createMissionTool,
  listMissionsTool,
  getMissionTool,
  exploreTool,
];

const orchestrationStatusTool: McpToolDefinition = {
  description:
    "Read the live orchestration run of this Mission: every task's status, the newest worker attempt per task (running / parked / failed / circuit-broken), and the latest run messages. Call this before steering, retrying, splitting, or cancelling a task.",
  inputSchema: {
    additionalProperties: false,
    properties: {},
    type: "object",
  },
  name: "orchestration_status",
};

export const MISSION_TOOLS: readonly McpToolDefinition[] = [
  transitionMissionTool,
  launchWorkersTool,
  messageWorkerTool,
  manageTaskTool,
  orchestrationStatusTool,
  exploreTool,
];

export const WORKER_TOOLS: readonly McpToolDefinition[] = [
  messageLeaderTool,
  completeTaskTool,
  updateTodosTool,
];

/** Strict role scoping: Plan delegates, Mission orchestrates, worker reports. */
export const toolsForKind = (kind: McpWorkspaceKind): readonly McpToolDefinition[] => {
  switch (kind) {
    case "plan": {
      return PLAN_TOOLS;
    }
    case "mission": {
      return MISSION_TOOLS;
    }
    case "worker": {
      return WORKER_TOOLS;
    }
  }
};

export const findTool = (kind: McpWorkspaceKind, name: string): McpToolDefinition | undefined =>
  toolsForKind(kind).find((tool) => tool.name === name);
