import { Effect } from "effect";
import { describe, expect, it } from "vite-plus/test";

import type {
  CompleteTaskInput,
  CreateMissionInput,
  CreateMissionResult,
  LaunchWorkersInput,
  LaunchWorkersResult,
  ManageTaskInput,
  McpWorkspaceKind,
  MessageLeaderInput,
  MessageWorkerInput,
  MissionToolExecutor,
  TransitionMissionInput,
  UpdateTodosInput,
} from "../../mission/mission-service.ts";
import { missionError } from "../../mission/mission-service.ts";
import type { WorkspaceRowDto } from "../../protocol.ts";
import { handleMcpMessage } from "../mcp-server.ts";
import type { McpReply } from "../mcp-server.ts";
import { findTool, MISSION_TOOLS, PLAN_TOOLS, toolsForKind, WORKER_TOOLS } from "../tools.ts";

const WORKSPACE_ID = "ws-1";

interface RecordedCalls {
  readonly completeTask: CompleteTaskInput[];
  readonly createMission: CreateMissionInput[];
  readonly launchWorkers: LaunchWorkersInput[];
  readonly manageTask: ManageTaskInput[];
  readonly messageLeader: MessageLeaderInput[];
  readonly messageWorker: MessageWorkerInput[];
  readonly transitionMission: TransitionMissionInput[];
  readonly updateTodos: UpdateTodosInput[];
}

interface Harness {
  readonly calls: RecordedCalls;
  readonly executor: MissionToolExecutor;
}

/** Executor double that records what the transport forwarded. */
const makeHarness = (): Harness => {
  const calls: RecordedCalls = {
    completeTask: [],
    createMission: [],
    launchWorkers: [],
    manageTask: [],
    messageLeader: [],
    messageWorker: [],
    transitionMission: [],
    updateTodos: [],
  };
  const executor: MissionToolExecutor = {
    completeTask: (_workspaceId, input) => {
      calls.completeTask.push(input);
      return Effect.succeed({ completed: true, taskId: input.workspaceId });
    },
    createMission: (_workspaceId, input) => {
      calls.createMission.push(input);
      return Effect.succeed({} as CreateMissionResult);
    },
    getMission: () => Effect.succeed(null),
    launchWorkers: (_workspaceId, input) => {
      calls.launchWorkers.push(input);
      return Effect.succeed({ runId: "run-1", taskCount: 1 } as LaunchWorkersResult);
    },
    listMissions: () => Effect.succeed([]),
    manageTask: (_workspaceId, input) => {
      calls.manageTask.push(input);
      return Effect.succeed({ action: input.action, taskId: input.taskId });
    },
    messageLeader: (_workspaceId, input) => {
      calls.messageLeader.push(input);
      return Effect.succeed({ kind: input.kind });
    },
    messageWorker: (_workspaceId, input) => {
      calls.messageWorker.push(input);
      return Effect.succeed({ taskId: input.taskId });
    },
    transitionMission: (_workspaceId, input) => {
      calls.transitionMission.push(input);
      return Effect.succeed({} as WorkspaceRowDto);
    },
    orchestrationStatus: () => Effect.succeed("no active orchestration run"),
    updateTodos: (_workspaceId, input) => {
      calls.updateTodos.push(input);
      return Effect.succeed(input.todos);
    },
  };
  return { calls, executor };
};

interface Outcome {
  readonly code: number | null;
  readonly isError: boolean;
  readonly text: string;
}

const outcomeOf = (reply: McpReply): Outcome => {
  switch (reply.kind) {
    case "accepted": {
      return { code: null, isError: false, text: "" };
    }
    case "error": {
      return { code: reply.code, isError: true, text: reply.message };
    }
    case "result": {
      const result = reply.result as {
        readonly content?: readonly { readonly text?: string }[];
        readonly isError?: boolean;
      };
      return {
        code: null,
        isError: result.isError === true,
        text: (result.content ?? []).map((part) => part.text ?? "").join("\n"),
      };
    }
  }
};

const callTool = async (
  harness: Harness,
  kind: McpWorkspaceKind,
  name: string,
  args: Record<string, unknown>,
): Promise<Outcome> => {
  const reply = await Effect.runPromise(
    handleMcpMessage({
      executor: harness.executor,
      kind,
      message: {
        id: 1,
        jsonrpc: "2.0",
        method: "tools/call",
        params: { arguments: args, name },
      },
      workspaceId: WORKSPACE_ID,
    }),
  );
  return outcomeOf(reply);
};

describe("role-scoped tool catalogs", () => {
  it("gives a plan workspace exactly the delegation tools", () => {
    expect(toolsForKind("plan")).toBe(PLAN_TOOLS);
    expect(toolsForKind("plan").map((tool) => tool.name)).toStrictEqual([
      "create_mission",
      "list_missions",
      "get_mission",
      "explore",
    ]);
  });

  it("gives a mission workspace its lifecycle plus leader tools", () => {
    expect(toolsForKind("mission")).toBe(MISSION_TOOLS);
    expect(MISSION_TOOLS).toHaveLength(6);
    expect(toolsForKind("mission").map((tool) => tool.name)).toStrictEqual([
      "transition_mission",
      "launch_workers",
      "message_worker",
      "manage_task",
      "orchestration_status",
      "explore",
    ]);
  });

  it("gives a worker workspace the leader-report, completion, and Todo tools", () => {
    expect(toolsForKind("worker")).toBe(WORKER_TOOLS);
    expect(WORKER_TOOLS).toHaveLength(3);
    expect(toolsForKind("worker").map((tool) => tool.name)).toStrictEqual([
      "message_leader",
      "complete_task",
      "update_todos",
    ]);
  });

  it("publishes the task and edge schema on transition_mission", () => {
    const properties = findTool("mission", "transition_mission")?.inputSchema.properties ?? {};
    expect(Object.keys(properties)).toStrictEqual([
      "branchName",
      "edges",
      "specSummary",
      "summary",
      "tasks",
      "to",
      "workflow",
    ]);

    const tasks = properties.tasks as {
      readonly items: { readonly properties: Record<string, unknown> };
      readonly type: string;
    };
    expect(tasks.type).toBe("array");
    expect(Object.keys(tasks.items.properties)).toStrictEqual([
      "description",
      "harnessId",
      "key",
      "maxRetries",
      "outputSchemaJson",
      "ownedPaths",
      "role",
      "title",
      "todos",
    ]);

    const edges = properties.edges as {
      readonly items: { readonly properties: Record<string, unknown> };
      readonly type: string;
    };
    expect(edges.type).toBe("array");
    expect(Object.keys(edges.items.properties)).toStrictEqual(["fromKey", "kind", "toKey"]);
  });

  it("rejects a tool from another role before it reaches the executor", async () => {
    const harness = makeHarness();
    const rejected = await callTool(harness, "worker", "transition_mission", { to: "build" });
    expect(rejected.isError).toBe(true);
    expect(rejected.text).toContain("not available to a worker workspace");
    expect(harness.calls.transitionMission).toHaveLength(0);
  });
});

describe("transition_mission tasks and edges", () => {
  it("parses a task DAG and forwards it to the executor", async () => {
    const harness = makeHarness();
    const outcome = await callTool(harness, "mission", "transition_mission", {
      edges: [
        { fromKey: "A", kind: "contract_data", toKey: "B" },
        { fromKey: "B", toKey: "C" },
      ],
      specSummary: "## Plan",
      tasks: [
        {
          description: "Write the contract",
          key: "A",
          maxRetries: 3,
          outputSchemaJson: '{"type":"object"}',
          ownedPaths: ["packages/server/src/orchestration"],
          role: "contract",
          title: "Contract",
        },
        { description: "Implement", harnessId: "vibe-acp", key: "B", title: "Build" },
        { description: "Verify", key: "C", role: "verify", title: "Verify" },
      ],
      to: "build",
    });

    expect(outcome.isError).toBe(false);
    expect(harness.calls.transitionMission).toStrictEqual([
      {
        edges: [
          { fromKey: "A", kind: "contract_data", toKey: "B" },
          { fromKey: "B", toKey: "C" },
        ],
        specSummary: "## Plan",
        tasks: [
          {
            description: "Write the contract",
            key: "A",
            maxRetries: 3,
            outputSchemaJson: '{"type":"object"}',
            ownedPaths: ["packages/server/src/orchestration"],
            role: "contract",
            title: "Contract",
          },
          { description: "Implement", harnessId: "vibe-acp", key: "B", title: "Build" },
          { description: "Verify", key: "C", role: "verify", title: "Verify" },
        ],
        to: "build",
      },
    ]);
  });

  it("keeps the transition without a DAG unchanged", async () => {
    const harness = makeHarness();
    const outcome = await callTool(harness, "mission", "transition_mission", {
      specSummary: "## Plan",
      to: "build",
    });

    expect(outcome.isError).toBe(false);
    expect(harness.calls.transitionMission).toStrictEqual([
      { specSummary: "## Plan", to: "build" },
    ]);
  });

  it("rejects malformed tasks, edges, and enums with -32602", async () => {
    const harness = makeHarness();

    const missingTitle = await callTool(harness, "mission", "transition_mission", {
      tasks: [{ description: "No title", key: "A" }],
      to: "build",
    });
    expect(missingTitle.code).toBe(-32_602);
    expect(missingTitle.text).toContain("transition_mission.tasks[0].title");

    const badRole = await callTool(harness, "mission", "transition_mission", {
      tasks: [{ description: "d", key: "A", role: "manager", title: "A" }],
      to: "build",
    });
    expect(badRole.code).toBe(-32_602);
    expect(badRole.text).toContain("transition_mission.tasks[0].role");

    const badEdgeKind = await callTool(harness, "mission", "transition_mission", {
      edges: [{ fromKey: "A", kind: "blocks", toKey: "B" }],
      tasks: [
        { description: "d", key: "A", title: "A" },
        { description: "d", key: "B", title: "B" },
      ],
      to: "build",
    });
    expect(badEdgeKind.code).toBe(-32_602);
    expect(badEdgeKind.text).toContain("transition_mission.edges[0].kind");

    const notAnArray = await callTool(harness, "mission", "transition_mission", {
      tasks: { key: "A" },
      to: "build",
    });
    expect(notAnArray.code).toBe(-32_602);
    expect(harness.calls.transitionMission).toHaveLength(0);
  });
});

describe("launch_workers", () => {
  it("forwards the frozen contract plus refined slices to the executor", async () => {
    const harness = makeHarness();
    const outcome = await callTool(harness, "mission", "launch_workers", {
      contractFiles: ["packages/server/src/orchestration/dag-graph.ts"],
      contractSummary: "Slices share `TaskSpecInput.todos`.",
      edges: [{ fromKey: "db", toKey: "api" }],
      tasks: [
        {
          description: "Implement the API slice",
          key: "api",
          ownedPaths: ["packages/server/src/api"],
          title: "API",
          todos: ["Add the route", "Add the handler test"],
        },
      ],
    });

    expect(outcome.isError).toBe(false);
    expect(harness.calls.launchWorkers).toStrictEqual([
      {
        contractFiles: ["packages/server/src/orchestration/dag-graph.ts"],
        contractSummary: "Slices share `TaskSpecInput.todos`.",
        edges: [{ fromKey: "db", toKey: "api" }],
        tasks: [
          {
            description: "Implement the API slice",
            key: "api",
            ownedPaths: ["packages/server/src/api"],
            title: "API",
            todos: ["Add the route", "Add the handler test"],
          },
        ],
      },
    ]);
  });

  it("accepts the contract freeze alone and leaves the DAG to the Mission", async () => {
    const harness = makeHarness();
    const outcome = await callTool(harness, "mission", "launch_workers", {
      contractSummary: "Nothing else to refine.",
    });

    expect(outcome.isError).toBe(false);
    expect(harness.calls.launchWorkers).toStrictEqual([
      { contractSummary: "Nothing else to refine." },
    ]);
  });

  it("rejects a call without contractSummary with -32602", async () => {
    const harness = makeHarness();
    const outcome = await callTool(harness, "mission", "launch_workers", {
      contractFiles: ["a.ts"],
    });

    expect(outcome.code).toBe(-32_602);
    expect(outcome.text).toContain("contractSummary");
    expect(harness.calls.launchWorkers).toHaveLength(0);
  });
});

describe("leader tools", () => {
  it("forwards message_worker with an explicit steer", async () => {
    const harness = makeHarness();
    const outcome = await callTool(harness, "mission", "message_worker", {
      message: "Stop editing the lockfile",
      mode: "steer",
      taskId: "task-7",
    });

    expect(outcome.isError).toBe(false);
    expect(harness.calls.messageWorker).toStrictEqual([
      {
        message: "Stop editing the lockfile",
        mode: "steer",
        taskId: "task-7",
        workspaceId: WORKSPACE_ID,
      },
    ]);
  });

  it("defaults message_worker mode to an implied reply", async () => {
    const harness = makeHarness();
    const outcome = await callTool(harness, "mission", "message_worker", {
      message: "Yes, use the existing helper",
      taskId: "task-7",
    });

    expect(outcome.isError).toBe(false);
    expect(harness.calls.messageWorker).toStrictEqual([
      { message: "Yes, use the existing helper", taskId: "task-7", workspaceId: WORKSPACE_ID },
    ]);
  });

  it("rejects message_worker without a task, message, or an unknown mode", async () => {
    const harness = makeHarness();

    expect(
      (await callTool(harness, "mission", "message_worker", { message: "hi" })).code,
    ).toBe(-32_602);
    expect((await callTool(harness, "mission", "message_worker", { taskId: "t" })).code).toBe(
      -32_602,
    );
    const badMode = await callTool(harness, "mission", "message_worker", {
      message: "hi",
      mode: "broadcast",
      taskId: "t",
    });
    expect(badMode.code).toBe(-32_602);
    expect(badMode.text).toContain("message_worker mode");
    expect(harness.calls.messageWorker).toHaveLength(0);
  });

  it("forwards manage_task split subtasks", async () => {
    const harness = makeHarness();
    const outcome = await callTool(harness, "mission", "manage_task", {
      action: "split",
      reason: "Too broad for one worker",
      subtasks: [
        { description: "First half", key: "A1", title: "A1" },
        { description: "Second half", key: "A2", title: "A2" },
      ],
      taskId: "task-3",
    });

    expect(outcome.isError).toBe(false);
    expect(harness.calls.manageTask).toStrictEqual([
      {
        action: "split",
        reason: "Too broad for one worker",
        subtasks: [
          { description: "First half", key: "A1", title: "A1" },
          { description: "Second half", key: "A2", title: "A2" },
        ],
        taskId: "task-3",
        workspaceId: WORKSPACE_ID,
      },
    ]);
  });

  it("rejects manage_task without a task, a bad action, or split with no subtasks", async () => {
    const harness = makeHarness();

    expect((await callTool(harness, "mission", "manage_task", { action: "cancel" })).code).toBe(
      -32_602,
    );
    const badAction = await callTool(harness, "mission", "manage_task", {
      action: "pause",
      taskId: "task-3",
    });
    expect(badAction.code).toBe(-32_602);
    const emptySplit = await callTool(harness, "mission", "manage_task", {
      action: "split",
      subtasks: [],
      taskId: "task-3",
    });
    expect(emptySplit.code).toBe(-32_602);
    expect(emptySplit.text).toContain("subtasks");
    expect(harness.calls.manageTask).toHaveLength(0);
  });
});

describe("worker tools", () => {
  it("forwards message_leader reports", async () => {
    const harness = makeHarness();
    const outcome = await callTool(harness, "worker", "message_leader", {
      kind: "stuck",
      message: "The migration file is locked by another worktree",
    });

    expect(outcome.isError).toBe(false);
    expect(harness.calls.messageLeader).toStrictEqual([
      {
        kind: "stuck",
        message: "The migration file is locked by another worktree",
        workspaceId: WORKSPACE_ID,
      },
    ]);
  });

  it("rejects message_leader with an unknown kind or no message", async () => {
    const harness = makeHarness();
    const badKind = await callTool(harness, "worker", "message_leader", {
      kind: "complaint",
      message: "hi",
    });
    expect(badKind.code).toBe(-32_602);
    expect(badKind.text).toContain("message_leader requires kind");
    expect((await callTool(harness, "worker", "message_leader", { kind: "progress" })).code).toBe(
      -32_602,
    );
    expect(harness.calls.messageLeader).toHaveLength(0);
  });

  it("forwards complete_task summaries and structured output", async () => {
    const harness = makeHarness();
    const outcome = await callTool(harness, "worker", "complete_task", {
      outputJson: { files: ["auth-store.ts"], status: "ok" },
      summary: "Added the auth store",
    });

    expect(outcome.isError).toBe(false);
    expect(harness.calls.completeTask).toStrictEqual([
      {
        outputJson: { files: ["auth-store.ts"], status: "ok" },
        summary: "Added the auth store",
        workspaceId: WORKSPACE_ID,
      },
    ]);
  });

  it("rejects complete_task without a summary or with non-object output", async () => {
    const harness = makeHarness();
    expect((await callTool(harness, "worker", "complete_task", { outputJson: {} })).code).toBe(
      -32_602,
    );
    const badOutput = await callTool(harness, "worker", "complete_task", {
      outputJson: ["not", "an", "object"],
      summary: "done",
    });
    expect(badOutput.code).toBe(-32_602);
    expect(badOutput.text).toContain("complete_task.outputJson");
    expect(harness.calls.completeTask).toHaveLength(0);
  });

  it("reports executor failures as a tool error the harness can read", async () => {
    const harness = makeHarness();
    const failing: MissionToolExecutor = {
      ...harness.executor,
      messageLeader: () =>
        Effect.fail(
          missionError("invalid_phase", "message_leader needs a running orchestration run"),
        ),
    };
    const reply = await Effect.runPromise(
      handleMcpMessage({
        executor: failing,
        kind: "worker",
        message: {
          id: 9,
          jsonrpc: "2.0",
          method: "tools/call",
          params: { arguments: { kind: "progress", message: "halfway" }, name: "message_leader" },
        },
        workspaceId: WORKSPACE_ID,
      }),
    );
    const outcome = outcomeOf(reply);
    expect(outcome.isError).toBe(true);
    expect(outcome.text).toContain("running orchestration run");
  });
});
