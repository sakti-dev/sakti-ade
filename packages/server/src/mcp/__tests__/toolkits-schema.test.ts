import { Effect, Stream } from "effect";
import type { Schema } from "effect";
import { Tool, Toolkit } from "effect/ai";
import { describe, expect, it } from "vite-plus/test";

import type {
  CompleteTaskInput,
  CreateMissionInput,
  CreateMissionResult,
  LaunchWorkersInput,
  LaunchWorkersResult,
  ManageTaskInput,
  MessageLeaderInput,
  MessageWorkerInput,
  MissionToolExecutor,
  TransitionMissionInput,
  UpdateTodosInput,
} from "../../mission/mission-service.ts";
import { MissionError } from "../../mission/mission-service.ts";
import type { WorkspaceRowDto } from "../../protocol.ts";
import { makeMissionHandlers } from "../toolkits/mission/handlers.ts";
import { MissionToolkit } from "../toolkits/mission/tools.ts";
import { makePlanHandlers } from "../toolkits/plan/handlers.ts";
import { PlanToolkit } from "../toolkits/plan/tools.ts";
import { makeWorkerHandlers } from "../toolkits/worker/handlers.ts";
import { WorkerToolkit } from "../toolkits/worker/tools.ts";

/**
 * The three domain toolkits are merged here only so one harness can drive all
 * nine tools through Effect `Schema` validation. Slice 2 registers them with
 * `McpServer` per workspace kind instead.
 */
const SaktiToolkit = Toolkit.merge(PlanToolkit, MissionToolkit, WorkerToolkit);

type SaktiToolName = keyof Toolkit.Tools<typeof SaktiToolkit> & string;

const WORKSPACE_ID = "ws-1";

interface ExecutorCall {
  readonly method: keyof MissionToolExecutor;
  readonly workspaceId: string;
  readonly input: unknown;
}

interface Harness {
  readonly calls: ExecutorCall[];
  readonly executor: MissionToolExecutor;
}

const MISSION_ROW: WorkspaceRowDto = {
  branch: "mission/ws-mission",
  id: "ws-mission",
  kind: "mission",
  name: "Demo Mission",
  projectId: "project-1",
} as WorkspaceRowDto;

/** Executor double that records what the handlers forwarded. */
const makeHarness = (overrides: Partial<MissionToolExecutor> = {}): Harness => {
  const calls: ExecutorCall[] = [];
  const record = (
    method: keyof MissionToolExecutor,
    workspaceId: string,
    input: unknown
  ) => {
    calls.push({ input, method, workspaceId });
  };
  const executor: MissionToolExecutor = {
    completeTask: (workspaceId, input) => {
      record("completeTask", workspaceId, input);
      return Effect.succeed({ completed: true });
    },
    createMission: (workspaceId, input) => {
      record("createMission", workspaceId, input);
      return Effect.succeed({
        status: "awaiting_approval",
      } as CreateMissionResult);
    },
    getMission: (workspaceId, missionId) => {
      record("getMission", workspaceId, missionId);
      return Effect.succeed(MISSION_ROW);
    },
    launchWorkers: (workspaceId, input) => {
      record("launchWorkers", workspaceId, input);
      return Effect.succeed({
        committed: true,
        runId: "run-1",
        taskCount: input.tasks?.length ?? 0,
      } as LaunchWorkersResult);
    },
    listMissions: (workspaceId) => {
      record("listMissions", workspaceId, undefined);
      return Effect.succeed([MISSION_ROW]);
    },
    manageTask: (workspaceId, input) => {
      record("manageTask", workspaceId, input);
      return Effect.succeed({ action: input.action });
    },
    messageLeader: (workspaceId, input) => {
      record("messageLeader", workspaceId, input);
      return Effect.succeed({ kind: input.kind });
    },
    messageWorker: (workspaceId, input) => {
      record("messageWorker", workspaceId, input);
      return Effect.succeed({ taskId: input.taskId });
    },
    orchestrationStatus: (workspaceId) => {
      record("orchestrationStatus", workspaceId, {});
      return Effect.succeed("no active orchestration run");
    },
    transitionMission: (workspaceId, input) => {
      record("transitionMission", workspaceId, input);
      return Effect.succeed(MISSION_ROW);
    },
    updateTodos: (workspaceId, input) => {
      record("updateTodos", workspaceId, input);
      return Effect.succeed(input.todos);
    },
    ...overrides,
  };
  return { calls, executor };
};

type Outcome =
  | { readonly kind: "success"; readonly value: unknown }
  | { readonly kind: "invalid"; readonly message: string }
  | { readonly kind: "failure"; readonly error: unknown };

/** The declared failure an outcome carries, when it failed. */
const errorOf = (outcome: Outcome): unknown =>
  outcome.kind === "failure" ? outcome.error : undefined;

/**
 * Drives one `tools/call` the way `McpServer` does: decode parameters through
 * the tool's `Schema`, run the handler, and report either the handler result or
 * the parameter-validation error.
 */
const invoke = (
  harness: Harness,
  name: SaktiToolName,
  params: Record<string, unknown>
): Promise<Outcome> => {
  const handlers = {
    ...makePlanHandlers(harness.executor, Effect.succeed(WORKSPACE_ID)),
    ...makeMissionHandlers(harness.executor, Effect.succeed(WORKSPACE_ID)),
    ...makeWorkerHandlers(harness.executor, Effect.succeed(WORKSPACE_ID)),
  };
  const program = Effect.gen(function* runTool() {
    const ready = yield* SaktiToolkit;
    const stream = yield* ready.handle(name, params as Schema.Json);
    const results = yield* Stream.runCollect(stream);
    const [first] = results;
    if (first === undefined) {
      return {
        kind: "invalid" as const,
        message: "handler produced no result",
      };
    }
    return first.isFailure
      ? { error: first.result, kind: "failure" as const }
      : { kind: "success" as const, value: first.result };
  }).pipe(Effect.provide(SaktiToolkit.toLayer(handlers)));

  return Effect.runPromise(
    Effect.match(program, {
      // Declared tool failures keep their `MissionError`; everything else is a
      // protocol-level parameter-validation failure.
      onFailure: (error): Outcome =>
        error instanceof MissionError
          ? { error, kind: "failure" }
          : { kind: "invalid", message: error.message },
      onSuccess: (outcome): Outcome => outcome,
    })
  );
};

interface AdvertisedProperty {
  readonly anyOf?: readonly AdvertisedProperty[];
  readonly enum?: readonly string[];
  readonly items?: AdvertisedProperty;
  readonly properties?: Record<string, AdvertisedProperty>;
  readonly required?: readonly string[];
  readonly type?: string;
}

/** The JSON Schema an MCP client receives for a tool's parameters. */
const schemaOf = (tool: Tool.Any): AdvertisedProperty => {
  const schema: unknown = Tool.getJsonSchema(tool);
  return schema as AdvertisedProperty;
};

const propertyOf = (tool: Tool.Any, key: string): AdvertisedProperty => {
  const { properties } = schemaOf(tool);
  const property = properties?.[key];
  if (property === undefined) {
    throw new Error(`${tool.name} does not advertise a ${key} parameter`);
  }
  return property;
};

/** Enums can hang off the optional `anyOf` branch, so look in both places. */
const enumOf = (property: AdvertisedProperty): readonly string[] | undefined =>
  property.enum ??
  property.anyOf?.find((branch) => branch.enum !== undefined)?.enum;

describe("toolkit schemas", () => {
  it("advertises the docs contract for all 10 tools", () => {
    const create = PlanToolkit.tools.create_mission;
    const list = PlanToolkit.tools.list_missions;
    const get = PlanToolkit.tools.get_mission;
    const transition = MissionToolkit.tools.transition_mission;
    const launchWorkers = MissionToolkit.tools.launch_workers;
    const messageWorker = MissionToolkit.tools.message_worker;
    const manageTask = MissionToolkit.tools.manage_task;
    const orchestrationStatus = MissionToolkit.tools.orchestration_status;
    const messageLeader = WorkerToolkit.tools.message_leader;
    const completeTask = WorkerToolkit.tools.complete_task;
    const updateTodos = WorkerToolkit.tools.update_todos;

    expect([
      create.name,
      list.name,
      get.name,
      transition.name,
      launchWorkers.name,
      messageWorker.name,
      manageTask.name,
      orchestrationStatus.name,
      messageLeader.name,
      completeTask.name,
      updateTodos.name,
    ]).toStrictEqual([
      "create_mission",
      "list_missions",
      "get_mission",
      "transition_mission",
      "launch_workers",
      "message_worker",
      "manage_task",
      "orchestration_status",
      "message_leader",
      "complete_task",
      "update_todos",
    ]);

    expect(schemaOf(create).required).toStrictEqual(["goal", "name"]);
    expect(schemaOf(list).required).toBeUndefined();
    expect(schemaOf(get).required).toStrictEqual(["missionId"]);
    expect(schemaOf(transition).required).toStrictEqual(["to"]);
    expect(schemaOf(launchWorkers).required).toStrictEqual(["contractSummary"]);
    expect(schemaOf(messageWorker).required).toStrictEqual([
      "message",
      "taskId",
    ]);
    expect(schemaOf(manageTask).required).toStrictEqual(["action", "taskId"]);
    expect(schemaOf(messageLeader).required).toStrictEqual(["kind", "message"]);
    expect(schemaOf(completeTask).required).toStrictEqual(["summary"]);

    expect(enumOf(propertyOf(create, "workflow"))).toStrictEqual([
      "full",
      "hotfix",
    ]);
    expect(enumOf(propertyOf(transition, "to"))).toStrictEqual([
      "build",
      "verify",
      "done",
    ]);
    expect(enumOf(propertyOf(transition, "workflow"))).toStrictEqual([
      "full",
      "hotfix",
    ]);
    expect(enumOf(propertyOf(messageWorker, "mode"))).toStrictEqual([
      "reply",
      "steer",
    ]);
    expect(enumOf(propertyOf(manageTask, "action"))).toStrictEqual([
      "cancel",
      "retry",
      "split",
    ]);
    expect(enumOf(propertyOf(messageLeader, "kind"))).toStrictEqual([
      "question",
      "stuck",
      "progress",
    ]);

    const tasks = propertyOf(transition, "tasks").anyOf?.[0]?.items;
    expect(enumOf(tasks?.properties?.role ?? {})).toStrictEqual([
      "contract",
      "worker",
      "wire",
      "verify",
    ]);
    expect(tasks?.required).toStrictEqual(["description", "key", "title"]);
    expect(new Set(Object.keys(tasks?.properties ?? {}))).toStrictEqual(
      new Set([
        "description",
        "harnessId",
        "key",
        "maxRetries",
        "outputSchemaJson",
        "ownedPaths",
        "role",
        "title",
        "todos",
      ])
    );

    const edges = propertyOf(transition, "edges").anyOf?.[0]?.items;
    expect(enumOf(edges?.properties?.kind ?? {})).toStrictEqual([
      "depends_on",
      "contract_data",
    ]);
    expect(edges?.required).toStrictEqual(["fromKey", "toKey"]);
  });

  it("advertises update_todos and the Work Slice Todo strings", () => {
    const updateTodos = WorkerToolkit.tools.update_todos;
    expect(schemaOf(updateTodos).required).toStrictEqual(["todos"]);

    const todoItems = propertyOf(updateTodos, "todos").items;
    expect(todoItems?.required).toStrictEqual(["content", "status"]);
    expect(enumOf(todoItems?.properties?.status ?? {})).toStrictEqual([
      "pending",
      "in_progress",
      "completed",
    ]);

    // A Work Slice carries its ordered Todo strings, not todo objects.
    const tasks = propertyOf(MissionToolkit.tools.transition_mission, "tasks")
      .anyOf?.[0]?.items;
    const sliceTodos = tasks?.properties?.todos?.anyOf?.[0];
    expect(sliceTodos?.type).toBe("array");
    expect(sliceTodos?.items).toMatchObject({ type: "string" });
  });

  it("keeps tool descriptions on the tool and on every documented parameter", () => {
    expect(PlanToolkit.tools.create_mission.description).toContain(
      "Approve Mission gate"
    );
    expect(MissionToolkit.tools.transition_mission.description).toContain(
      "Approve to Build"
    );
    expect(WorkerToolkit.tools.complete_task.description).toContain(
      "Commit your changes first"
    );

    expect(propertyOf(PlanToolkit.tools.create_mission, "name")).toMatchObject({
      type: "string",
    });
    expect(
      propertyOf(MissionToolkit.tools.transition_mission, "specSummary")
        .anyOf?.[0]?.type
    ).toBe("string");
  });

  it("rejects invalid parameters before the executor runs", async () => {
    const harness = makeHarness();

    const missingGoal = await invoke(harness, "create_mission", {
      name: "Demo",
    });
    const badWorkflow = await invoke(harness, "create_mission", {
      goal: "Ship it",
      name: "Demo",
      workflow: "fast",
    });
    const badTransition = await invoke(harness, "transition_mission", {
      to: "ship",
    });
    const badTask = await invoke(harness, "transition_mission", {
      tasks: [{ key: "a", title: "A" }],
      to: "build",
    });
    const badEdge = await invoke(harness, "transition_mission", {
      edges: [{ fromKey: "a" }],
      to: "build",
    });
    const badAction = await invoke(harness, "manage_task", {
      action: "pause",
      taskId: "t-1",
    });
    const badMode = await invoke(harness, "message_worker", {
      message: "hello",
      mode: "shout",
      taskId: "t-1",
    });
    const badKind = await invoke(harness, "message_leader", {
      kind: "help",
      message: "help",
    });
    const badOutputJson = await invoke(harness, "complete_task", {
      outputJson: "not-an-object",
      summary: "done",
    });
    const badTodoStatus = await invoke(harness, "update_todos", {
      todos: [{ content: "ship it", status: "done" }],
    });
    const missingMissionId = await invoke(harness, "get_mission", {});

    for (const outcome of [
      missingGoal,
      badWorkflow,
      badTransition,
      badTask,
      badEdge,
      badAction,
      badMode,
      badKind,
      badOutputJson,
      badTodoStatus,
      missingMissionId,
    ]) {
      expect(outcome.kind).toBe("invalid");
    }
    expect(harness.calls).toHaveLength(0);
  });

  it("forwards create_mission, list_missions, and get_mission to the executor", async () => {
    const harness = makeHarness();

    const created = await invoke(harness, "create_mission", {
      goal: "# Goal\n\nShip it",
      harnessId: "vibe-acp",
      name: "Demo Mission",
      workflow: "hotfix",
    });
    const listed = await invoke(harness, "list_missions", {});
    const fetched = await invoke(harness, "get_mission", {
      missionId: "ws-mission",
    });

    expect(created).toStrictEqual({
      kind: "success",
      value: { status: "awaiting_approval" },
    });
    expect(listed).toStrictEqual({
      kind: "success",
      value: { missions: [MISSION_ROW] },
    });
    expect(fetched).toStrictEqual({
      kind: "success",
      value: { mission: MISSION_ROW },
    });

    expect(harness.calls.map((call) => call.method)).toStrictEqual([
      "createMission",
      "listMissions",
      "getMission",
    ]);
    expect(harness.calls[0]?.workspaceId).toBe(WORKSPACE_ID);
    expect(harness.calls[0]?.input).toStrictEqual({
      goal: "# Goal\n\nShip it",
      harnessId: "vibe-acp",
      name: "Demo Mission",
      workflow: "hotfix",
    } satisfies CreateMissionInput);
    expect(harness.calls[1]?.workspaceId).toBe(WORKSPACE_ID);
    expect(harness.calls[2]?.input).toBe("ws-mission");
  });

  it("reports an unknown mission as a MissionError the harness can read", async () => {
    const harness = makeHarness({ getMission: () => Effect.succeed(null) });

    const outcome = await invoke(harness, "get_mission", {
      missionId: "missing",
    });

    expect(outcome.kind).toBe("failure");
    expect(errorOf(outcome)).toBeInstanceOf(MissionError);
    expect(errorOf(outcome)).toMatchObject({
      message: "unknown mission: missing",
    });
  });

  it("forwards transition_mission including the task DAG", async () => {
    const harness = makeHarness();

    const outcome = await invoke(harness, "transition_mission", {
      branchName: "mission/demo",
      edges: [{ fromKey: "spec", kind: "contract_data", toKey: "impl" }],
      specSummary: "## Plan",
      tasks: [
        {
          description: "Write the spec",
          key: "spec",
          maxRetries: 3,
          ownedPaths: ["docs/plan.md"],
          outputSchemaJson: '{"type":"object"}',
          role: "contract",
          title: "Spec",
        },
        {
          description: "Implement it",
          harnessId: "vibe-acp",
          key: "impl",
          title: "Impl",
        },
      ],
      to: "build",
      workflow: "full",
    });

    expect(outcome).toStrictEqual({ kind: "success", value: MISSION_ROW });
    expect(harness.calls).toHaveLength(1);
    expect(harness.calls[0]?.method).toBe("transitionMission");
    expect(harness.calls[0]?.input).toStrictEqual({
      branchName: "mission/demo",
      edges: [{ fromKey: "spec", kind: "contract_data", toKey: "impl" }],
      specSummary: "## Plan",
      tasks: [
        {
          description: "Write the spec",
          key: "spec",
          maxRetries: 3,
          outputSchemaJson: '{"type":"object"}',
          ownedPaths: ["docs/plan.md"],
          role: "contract",
          title: "Spec",
        },
        {
          description: "Implement it",
          harnessId: "vibe-acp",
          key: "impl",
          title: "Impl",
        },
      ],
      to: "build",
      workflow: "full",
    } satisfies TransitionMissionInput);
  });

  it("forwards the Contract Freeze to launch_workers", async () => {
    const harness = makeHarness();

    const outcome = await invoke(harness, "launch_workers", {
      contractFiles: ["packages/server/src/orchestration/dag-graph.ts"],
      contractSummary: "Slices share `TaskSpecInput.todos`.",
      edges: [{ fromKey: "db", kind: "depends_on", toKey: "api" }],
      tasks: [
        {
          description: "Implement the db slice",
          key: "db",
          ownedPaths: ["packages/server/src/db"],
          title: "DB",
          todos: ["Add the column", "Migrate"],
        },
      ],
    });

    expect(outcome).toStrictEqual({
      kind: "success",
      value: { committed: true, runId: "run-1", taskCount: 1 },
    });
    expect(harness.calls).toHaveLength(1);
    expect(harness.calls[0]?.method).toBe("launchWorkers");
    expect(harness.calls[0]?.workspaceId).toBe(WORKSPACE_ID);
    expect(harness.calls[0]?.input).toStrictEqual({
      contractFiles: ["packages/server/src/orchestration/dag-graph.ts"],
      contractSummary: "Slices share `TaskSpecInput.todos`.",
      edges: [{ fromKey: "db", kind: "depends_on", toKey: "api" }],
      tasks: [
        {
          description: "Implement the db slice",
          key: "db",
          ownedPaths: ["packages/server/src/db"],
          title: "DB",
          todos: ["Add the column", "Migrate"],
        },
      ],
    } satisfies LaunchWorkersInput);
  });

  it("forwards message_worker and manage_task to the executor", async () => {
    const harness = makeHarness();

    const messaged = await invoke(harness, "message_worker", {
      message: "Focus on the parser",
      mode: "steer",
      taskId: "t-1",
    });
    const managed = await invoke(harness, "manage_task", {
      action: "split",
      reason: "too large",
      subtasks: [{ description: "Part one", key: "p1", title: "Part one" }],
      taskId: "t-1",
    });

    expect(messaged).toStrictEqual({
      kind: "success",
      value: { taskId: "t-1" },
    });
    expect(managed).toStrictEqual({
      kind: "success",
      value: { action: "split" },
    });
    expect(harness.calls.map((call) => call.method)).toStrictEqual([
      "messageWorker",
      "manageTask",
    ]);
    expect(harness.calls[0]?.input).toStrictEqual({
      message: "Focus on the parser",
      mode: "steer",
      taskId: "t-1",
      workspaceId: WORKSPACE_ID,
    } satisfies MessageWorkerInput);
    expect(harness.calls[1]?.input).toStrictEqual({
      action: "split",
      reason: "too large",
      subtasks: [{ description: "Part one", key: "p1", title: "Part one" }],
      taskId: "t-1",
      workspaceId: WORKSPACE_ID,
    } satisfies ManageTaskInput);
  });

  it("rejects a split without subtasks before reaching the executor", async () => {
    const harness = makeHarness();

    const outcome = await invoke(harness, "manage_task", {
      action: "split",
      taskId: "t-1",
    });

    expect(outcome.kind).toBe("failure");
    expect(errorOf(outcome)).toMatchObject({
      message: 'manage_task action "split" requires subtasks',
    });
    expect(harness.calls).toHaveLength(0);
  });

  it("forwards message_leader and complete_task to the executor", async () => {
    const harness = makeHarness();

    const leader = await invoke(harness, "message_leader", {
      kind: "stuck",
      message: "Blocked on the migration",
    });
    const completed = await invoke(harness, "complete_task", {
      outputJson: { files: ["a.ts"] },
      summary: "Done and verified",
    });

    expect(leader).toStrictEqual({ kind: "success", value: { kind: "stuck" } });
    expect(completed).toStrictEqual({
      kind: "success",
      value: { completed: true },
    });
    expect(harness.calls.map((call) => call.method)).toStrictEqual([
      "messageLeader",
      "completeTask",
    ]);
    expect(harness.calls[0]?.input).toStrictEqual({
      kind: "stuck",
      message: "Blocked on the migration",
      workspaceId: WORKSPACE_ID,
    } satisfies MessageLeaderInput);
    expect(harness.calls[1]?.input).toStrictEqual({
      outputJson: { files: ["a.ts"] },
      summary: "Done and verified",
      workspaceId: WORKSPACE_ID,
    } satisfies CompleteTaskInput);
  });

  it("forwards update_todos and keeps the executor's answer", async () => {
    const harness = makeHarness();

    const outcome = await invoke(harness, "update_todos", {
      todos: [
        { content: "read the schema", status: "completed" },
        { content: "write the handler", status: "in_progress" },
      ],
    });

    expect(outcome).toStrictEqual({
      kind: "success",
      value: [
        { content: "read the schema", status: "completed" },
        { content: "write the handler", status: "in_progress" },
      ],
    });
    expect(harness.calls.map((call) => call.method)).toStrictEqual(["updateTodos"]);
    expect(harness.calls[0]?.input).toStrictEqual({
      todos: [
        { content: "read the schema", status: "completed" },
        { content: "write the handler", status: "in_progress" },
      ],
      workspaceId: WORKSPACE_ID,
    } satisfies UpdateTodosInput);
  });

  it("surfaces an executor MissionError as a declared tool failure", async () => {
    const harness = makeHarness({
      transitionMission: () =>
        Effect.fail(
          new MissionError({
            code: "invalid_transition",
            message: "no build yet",
          })
        ),
    });

    const outcome = await invoke(harness, "transition_mission", {
      to: "build",
    });

    expect(outcome.kind).toBe("failure");
    expect(errorOf(outcome)).toBeInstanceOf(MissionError);
    expect(errorOf(outcome)).toMatchObject({
      code: "invalid_transition",
      message: "no build yet",
    });
  });
});
