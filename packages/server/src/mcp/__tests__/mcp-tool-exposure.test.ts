import { Effect } from "effect";
import type { Schema } from "effect";
import type { Tool } from "effect/ai";
import { Toolkit } from "effect/ai";
import { describe, expect, it } from "vite-plus/test";

import type {
  LaunchWorkersResult,
  MissionToolExecutor,
} from "../../mission/mission-service.ts";
import type { WorkspaceRowDto } from "../../protocol.ts";
import { McpInvocationContext } from "../mcp-invocation-context.ts";
import type {
  McpInvocationContextShape,
  McpToolExposureMode,
  McpWorkspaceKind,
} from "../mcp-invocation-context.ts";
import {
  ACCESS_DENIED_ERROR_CODE,
  reads,
  toToolkitLayer,
  writesMission,
  writesPlan,
} from "../mcp-tool-access.ts";
import {
  CORE_TOOLS,
  DIRECT_TOOLS,
  MAX_PROXY_SCHEMA_BYTES,
  MAX_RESULTS,
  MAX_SESSIONS,
  McpToolExposure,
  PROXY_DIRECT_TOOLS,
  directToolsFor,
  jsonByteLength,
  packProxyTools,
} from "../mcp-tool-exposure.ts";
import type {
  ListedToolMatch,
  ProxyToolMatch,
  ToolCatalogEntry,
  ToolSearchResult,
} from "../mcp-tool-exposure.ts";
import { makeMissionHandlers } from "../toolkits/mission/handlers.ts";
import { MissionToolkit } from "../toolkits/mission/tools.ts";
import { makePlanHandlers } from "../toolkits/plan/handlers.ts";
import { PlanToolkit } from "../toolkits/plan/tools.ts";
import { makeToolSearchHandlers, makeToolkitInvoker } from "../toolkits/tool-search/handlers.ts";
import { TOOL_CALL, TOOL_SEARCH, ToolCallError } from "../toolkits/tool-search/tools.ts";

const WORKSPACE_ID = "ws-plan-1";
const SESSION_ID = "session-1";

const contextFor = (kind: McpWorkspaceKind): McpInvocationContextShape => ({
  exposureMode: "deferred-proxy",
  kind,
  workspaceId: `ws-${kind}`,
});

/** Counting `notifications/tools/list_changed` emitter. */
const makeNotifier = (): {
  readonly calls: () => number;
  readonly notify: () => Effect.Effect<void>;
} => {
  let calls = 0;
  return {
    calls: () => calls,
    notify: () => {
      calls += 1;
      return Effect.succeed(undefined);
    },
  };
};

const namesOf = (
  tools: readonly ListedToolMatch[] | readonly ProxyToolMatch[],
): readonly string[] => tools.map((tool) => tool.name);

const entryOf = (
  name: string,
  description: string,
  inputSchema: ToolCatalogEntry["inputSchema"] = {},
): ToolCatalogEntry => ({ description, inputSchema, name });

const searchDeferred = (
  exposure: McpToolExposure,
  query: string,
  kind: McpWorkspaceKind,
  sessionId = SESSION_ID,
): Promise<ToolSearchResult> =>
  Effect.runPromise(
    exposure.search(sessionId, query, {
      allowedTools: CORE_TOOLS[kind],
      mode: "deferred",
    }),
  );

describe("McpToolExposure", () => {
  it("exposes the role's core tools verbatim in full mode", async () => {
    const notifier = makeNotifier();
    const exposure = new McpToolExposure({
      announceListChanged: notifier.notify,
    });

    const result = await Effect.runPromise(
      exposure.search(SESSION_ID, "list missions", {
        allowedTools: CORE_TOOLS.plan,
        mode: "full",
      }),
    );

    expect(exposure.listedTools(SESSION_ID, { kind: "plan", mode: "full" })).toStrictEqual(
      CORE_TOOLS.plan,
    );
    expect(exposure.isListed(SESSION_ID, "create_mission", "full")).toBe(true);
    expect(result.mode).toBe("full");
    expect(namesOf(result.tools)).toStrictEqual(["list_missions"]);
    // Nothing is deferred, so there is no list to refresh.
    expect(notifier.calls()).toBe(0);
    expect(exposure.sessionCount).toBe(0);
  });

  it("lists only core tools plus tool_search in deferred mode before discovery", () => {
    const exposure = new McpToolExposure();

    for (const kind of ["mission", "plan", "worker"] as const) {
      expect(exposure.listedTools(SESSION_ID, { kind, mode: "deferred" })).toStrictEqual(
        DIRECT_TOOLS[kind],
      );
      expect(DIRECT_TOOLS[kind]).toStrictEqual([...CORE_TOOLS[kind], TOOL_SEARCH]);
    }
    expect(directToolsFor("plan", "deferred")).toStrictEqual(DIRECT_TOOLS.plan);
    expect(exposure.isListed(SESSION_ID, "list_missions", "deferred")).toBe(false);
  });

  it("unlocks a deferred match and grows the advertised list", async () => {
    const notifier = makeNotifier();
    // A future role surface: the extra tool is searchable but not direct.
    const catalog = [
      ...CORE_TOOLS.plan.map((name) => entryOf(name, "Plan tool.")),
      entryOf("review_mission", "Request an adversarial review of a Mission."),
    ];
    const exposure = new McpToolExposure({
      announceListChanged: notifier.notify,
      catalog,
    });

    const result = await Effect.runPromise(
      exposure.search(SESSION_ID, "review", {
        allowedTools: catalog.map((entry) => entry.name),
        mode: "deferred",
      }),
    );

    expect(notifier.calls()).toBe(1);
    expect(result.mode).toBe("deferred");
    expect(namesOf(result.tools)).toStrictEqual(["review_mission"]);
    expect(exposure.isListed(SESSION_ID, "review_mission", "deferred")).toBe(true);
    expect(exposure.listedTools(SESSION_ID, { kind: "plan", mode: "deferred" })).toStrictEqual([
      ...DIRECT_TOOLS.plan,
      "review_mission",
    ]);
  });

  it("tracks a discovered core tool without duplicating the listing", async () => {
    const notifier = makeNotifier();
    const exposure = new McpToolExposure({
      announceListChanged: notifier.notify,
    });

    const result = await searchDeferred(exposure, "list missions", "plan");

    expect(notifier.calls()).toBe(1);
    expect(namesOf(result.tools)).toStrictEqual(["list_missions"]);
    // Deferred results stay small: names and descriptions, never schemas.
    expect(result.tools[0]).toStrictEqual({
      description: "List this project's Missions with their status and phase.",
      name: "list_missions",
    });
    expect(exposure.isListed(SESSION_ID, "list_missions", "deferred")).toBe(true);
    expect(exposure.listedTools(SESSION_ID, { kind: "plan", mode: "deferred" })).toStrictEqual(
      DIRECT_TOOLS.plan,
    );
  });

  it("does not announce when nothing matched", async () => {
    const notifier = makeNotifier();
    const exposure = new McpToolExposure({
      announceListChanged: notifier.notify,
    });

    const result = await searchDeferred(exposure, "teleport", "plan");

    expect(result.tools).toStrictEqual([]);
    expect(notifier.calls()).toBe(0);
    expect(exposure.sessionCount).toBe(0);
  });

  it("lists every permitted tool for an empty query", async () => {
    const exposure = new McpToolExposure();

    const result = await searchDeferred(exposure, "   ", "worker");

    expect(new Set(namesOf(result.tools))).toStrictEqual(new Set(CORE_TOOLS.worker));
  });

  it("ranks an exact name above a substring match and caps the result count", async () => {
    const exposure = new McpToolExposure({
      catalog: [
        entryOf("create_mission", "Stage a new Mission."),
        entryOf("get_mission", "Read one Mission."),
        entryOf("list_missions", "List Missions."),
      ],
    });

    const ranked = await searchDeferred(exposure, "get_mission mission", "plan");

    expect(namesOf(ranked.tools)).toStrictEqual(["get_mission", "create_mission", "list_missions"]);
  });

  it("never returns more than MAX_RESULTS matches", async () => {
    const catalog = Array.from({ length: MAX_RESULTS + 5 }, (_unused, index) =>
      entryOf(`tool_${index}`, "Helper tool."),
    );
    const exposure = new McpToolExposure({ catalog });
    const allowedTools = catalog.map((entry) => entry.name);

    const result = await Effect.runPromise(
      exposure.search(SESSION_ID, "helper", {
        allowedTools,
        mode: "deferred",
      }),
    );

    expect(result.tools).toHaveLength(MAX_RESULTS);
  });

  it("keeps the session LRU bounded", async () => {
    const exposure = new McpToolExposure({
      catalog: [entryOf("create_mission", "Stage a new Mission.")],
      maxSessions: 2,
    });

    await searchDeferred(exposure, "create_mission", "plan", "session-a");
    await searchDeferred(exposure, "create_mission", "plan", "session-b");
    await searchDeferred(exposure, "create_mission", "plan", "session-c");

    expect(exposure.sessionCount).toBe(2);
    expect(exposure.isListed("session-a", "create_mission", "deferred")).toBe(false);
    expect(exposure.isListed("session-b", "create_mission", "deferred")).toBe(true);
    expect(exposure.isListed("session-c", "create_mission", "deferred")).toBe(true);
  });

  it("evicts the least recently used session, not the oldest", async () => {
    const exposure = new McpToolExposure({
      catalog: [entryOf("create_mission", "Stage a new Mission.")],
      maxSessions: 2,
    });

    await searchDeferred(exposure, "create_mission", "plan", "session-a");
    await searchDeferred(exposure, "create_mission", "plan", "session-b");
    // Touching `session-a` makes `session-b` the least recently used.
    await searchDeferred(exposure, "create_mission", "plan", "session-a");
    await searchDeferred(exposure, "create_mission", "plan", "session-c");

    expect(exposure.isListed("session-a", "create_mission", "deferred")).toBe(true);
    expect(exposure.isListed("session-b", "create_mission", "deferred")).toBe(false);
    expect(exposure.isListed("session-c", "create_mission", "deferred")).toBe(true);
  });

  it("defaults to the bounded MAX_SESSIONS budget", () => {
    expect(MAX_SESSIONS).toBe(256);
    expect(new McpToolExposure().sessionCount).toBe(0);
  });
});

describe("McpToolExposure deferred-proxy", () => {
  it("returns searchable schemas inline without announcing a list change", async () => {
    const notifier = makeNotifier();
    const exposure = new McpToolExposure({
      announceListChanged: notifier.notify,
    });

    const result = await Effect.runPromise(
      exposure.search(SESSION_ID, "create mission", {
        allowedTools: CORE_TOOLS.plan,
        mode: "deferred-proxy",
      }),
    );

    expect(result.mode).toBe("deferred-proxy");
    expect(notifier.calls()).toBe(0);
    expect(namesOf(result.tools)).toContain("create_mission");
    if (result.mode !== "deferred-proxy") {
      throw new Error("expected a proxy result");
    }

    const create = result.tools.find((tool) => tool.name === "create_mission");
    expect(create?.inputSchema).toBeDefined();
    // The inline schema is the compacted declaration, not Effect's raw output.
    const serializedSchema = JSON.stringify(create?.inputSchema);
    expect(serializedSchema).not.toContain("anyOf");
    expect(serializedSchema).not.toContain("oneOf");
    expect(serializedSchema).toContain("workflow");
  });

  it("keeps tools/list fixed across a proxy search", async () => {
    const exposure = new McpToolExposure();

    const before = exposure.listedTools(SESSION_ID, {
      kind: "plan",
      mode: "deferred-proxy",
    });
    await Effect.runPromise(
      exposure.search(SESSION_ID, "create_mission", {
        allowedTools: CORE_TOOLS.plan,
        mode: "deferred-proxy",
      }),
    );

    expect(before).toStrictEqual(PROXY_DIRECT_TOOLS.plan);
    expect(PROXY_DIRECT_TOOLS.plan).toStrictEqual([...CORE_TOOLS.plan, TOOL_SEARCH, TOOL_CALL]);
    expect(
      exposure.listedTools(SESSION_ID, { kind: "plan", mode: "deferred-proxy" }),
    ).toStrictEqual(before);
    expect(exposure.isListed(SESSION_ID, "create_mission", "deferred-proxy")).toBe(false);
    expect(exposure.sessionCount).toBe(0);
  });

  it(`stays within ${MAX_PROXY_SCHEMA_BYTES} bytes for oversized schemas`, async () => {
    const padded = "x".repeat(1500);
    const catalog = Array.from({ length: MAX_RESULTS }, (_unused, index) =>
      entryOf(`padded_tool_${index}`, `Padded helper ${padded}`, {
        properties: Object.fromEntries(
          Array.from({ length: 12 }, (_unusedInner, propertyIndex) => [
            `field_${propertyIndex}`,
            { description: padded, type: "string" },
          ]),
        ),
        type: "object",
      } as ToolCatalogEntry["inputSchema"]),
    );
    const exposure = new McpToolExposure({ catalog });

    const result = await Effect.runPromise(
      exposure.search(SESSION_ID, "padded helper", {
        allowedTools: catalog.map((entry) => entry.name),
        mode: "deferred-proxy",
      }),
    );

    if (result.mode !== "deferred-proxy") {
      throw new Error(`expected a proxy result, received ${result.mode}`);
    }
    expect(jsonByteLength(result.tools)).toBeLessThanOrEqual(MAX_PROXY_SCHEMA_BYTES);
    expect(result.bytes).toBe(jsonByteLength(result.tools));
    expect(result.tools.length).toBeGreaterThan(0);
    // Later matches are degraded to bare name plus description to fit.
    expect(result.tools.some((tool) => tool.inputSchema === undefined)).toBe(true);
  });

  it("degrades withSchema to compact to a truncated description", () => {
    const description = "y".repeat(400);
    const entries = [
      entryOf("tool_with_schema", "Short.", {
        properties: { note: { type: "string" } },
        type: "object",
      } as ToolCatalogEntry["inputSchema"]),
      entryOf("tool_without_schema", description, {
        properties: { note: { type: "string" } },
        type: "object",
      } as ToolCatalogEntry["inputSchema"]),
    ];

    // Roomy budget: both tools keep their schemas.
    const roomy = packProxyTools(entries, MAX_PROXY_SCHEMA_BYTES);
    expect(roomy.tools.every((tool) => tool.inputSchema !== undefined)).toBe(true);

    // Tight budget: the padded entry loses its schema, then its description.
    const tight = packProxyTools(entries, 300);
    expect(tight.bytes).toBeLessThanOrEqual(300);
    expect(tight.tools[0]).toStrictEqual({
      description: "Short.",
      inputSchema: { properties: { note: { type: "string" } }, type: "object" },
      name: "tool_with_schema",
    });
    const [, compact] = tight.tools;
    expect(compact?.inputSchema).toBeUndefined();
    expect(compact?.description.length).toBeLessThan(description.length);
    expect(compact?.description.endsWith("...")).toBe(true);

    // A budget too small for even one entry returns nothing rather than overrunning.
    const starved = packProxyTools(entries, 4);
    expect(starved).toStrictEqual({ bytes: 2, tools: [] });
  });
});

/** Executor double that records what the guarded handlers forwarded. */
const makeExecutor = (): {
  readonly calls: { readonly input: unknown; readonly method: string }[];
  readonly executor: MissionToolExecutor;
} => {
  const calls: { readonly input: unknown; readonly method: string }[] = [];
  const record = (method: string, input: unknown) => {
    calls.push({ input, method });
  };
  const row = {
    branch: "mission/ws",
    id: "ws-mission",
    kind: "mission",
    name: "Demo",
    projectId: "p",
  } as WorkspaceRowDto;
  const executor: MissionToolExecutor = {
    completeTask: (workspaceId, input) => {
      record("completeTask", { input, workspaceId });
      return Effect.succeed({ completed: true });
    },
    createMission: (workspaceId, input) => {
      record("createMission", { input, workspaceId });
      return Effect.succeed({
        approval: {
          baseBranch: "main",
          branchPreview: "mission/demo",
          goal: input.goal,
          harnessId: null,
          kind: "approve_mission" as const,
          name: input.name,
          requestedAt: "2026-01-01T00:00:00.000Z",
        },
        planWorkspace: row,
        status: "awaiting_approval" as const,
      });
    },
    getMission: (workspaceId, missionId) => {
      record("getMission", { missionId, workspaceId });
      return Effect.succeed(row);
    },
    launchWorkers: (workspaceId, input) => {
      record("launchWorkers", { input, workspaceId });
      return Effect.succeed({ runId: "run-1", taskCount: 1 } as LaunchWorkersResult);
    },
    listMissions: (workspaceId) => {
      record("listMissions", workspaceId);
      return Effect.succeed([row]);
    },
    manageTask: (workspaceId, input) => {
      record("manageTask", { input, workspaceId });
      return Effect.succeed({ action: input.action });
    },
    messageLeader: (workspaceId, input) => {
      record("messageLeader", { input, workspaceId });
      return Effect.succeed({ kind: input.kind });
    },
    messageWorker: (workspaceId, input) => {
      record("messageWorker", { input, workspaceId });
      return Effect.succeed({ taskId: input.taskId });
    },
    orchestrationStatus: (workspaceId) => {
      record("orchestrationStatus", { workspaceId });
      return Effect.succeed("no active orchestration run");
    },
    transitionMission: (workspaceId, input) => {
      record("transitionMission", { input, workspaceId });
      return Effect.succeed(row);
    },
    updateTodos: (workspaceId, input) => {
      record("updateTodos", { input, workspaceId });
      return Effect.succeed(input.todos);
    },
  };
  return { calls, executor };
};

/** Both writable toolkits, wired exactly like production: declarations gate handlers. */
const DomainToolkit = Toolkit.merge(PlanToolkit, MissionToolkit);

const makeDomainLayer = (executor: MissionToolExecutor) =>
  toToolkitLayer(
    DomainToolkit,
    {
      create_mission: writesPlan(),
      get_mission: reads(["plan"]),
      launch_workers: writesMission(),
      list_missions: reads(["plan"]),
      manage_task: writesMission(),
      message_worker: writesMission(),
      orchestration_status: reads(["mission"]),
      transition_mission: writesMission(),
    },
    {
      ...makeMissionHandlers(executor, Effect.succeed(WORKSPACE_ID)),
      ...makePlanHandlers(executor, Effect.succeed(WORKSPACE_ID)),
    },
  );

type DomainInvoke = (name: string, params: Schema.Json) => Effect.Effect<unknown, unknown>;

/**
 * Runs `body` with the domain toolkit resolved, so `tool_call` delegates into a
 * toolkit whose handlers are wrapped by `McpToolAccess` exactly as in
 * production.
 */
const withDomain = <A>(
  executor: MissionToolExecutor,
  kind: McpWorkspaceKind,
  body: (invoke: DomainInvoke) => Effect.Effect<A, unknown>,
): Promise<unknown> =>
  Effect.runPromise(
    Effect.gen(function* resolveDomain() {
      const toolkit = yield* DomainToolkit;
      const invoker = makeToolkitInvoker(toolkit);
      const outcome = yield* Effect.match(body(invoker.invoke), {
        onFailure: (error) => error,
        onSuccess: (value) => value,
      });
      return outcome;
    }).pipe(
      Effect.provide(makeDomainLayer(executor)),
      Effect.provideService(McpInvocationContext, contextFor(kind)),
    ),
  );

/** Handler context double for calling a toolkit handler outside `McpServer`. */
const handlerContext = {
  modelOutput: () => Effect.succeed(undefined),
  preliminary: () => Effect.succeed(undefined),
} satisfies Toolkit.HandlerContext<Tool.Any>;

const searchHandler = (
  exposure: McpToolExposure,
  kind: McpWorkspaceKind,
  mode: McpToolExposureMode,
  sessionId = SESSION_ID,
) =>
  makeToolSearchHandlers({
    exposure,
    invoke: () => Effect.fail(new ToolCallError({ message: "tool_search never delegates" })),
    request: {
      kind: Effect.succeed(kind),
      mode: Effect.succeed(mode),
      sessionId: Effect.succeed(sessionId),
    },
  }).tool_search;

/** Drives `tool_call` once through the toolkit handler, guards included. */
const callTool = (
  executor: MissionToolExecutor,
  kind: McpWorkspaceKind,
  name: string,
  args: Record<string, unknown>,
): Promise<unknown> =>
  withDomain(executor, kind, (invoke) => {
    const handlers = makeToolSearchHandlers({
      exposure: new McpToolExposure(),
      invoke,
      request: {
        kind: Effect.succeed(kind),
        mode: Effect.succeed("deferred-proxy"),
        sessionId: Effect.succeed(SESSION_ID),
      },
    });
    return handlers.tool_call({ arguments: args, name }, handlerContext);
  });

/** Narrows a failure so its JSON-RPC shape can be asserted. */
const errorCode = (value: unknown): number | undefined =>
  typeof value === "object" &&
  value !== null &&
  typeof (value as { readonly code?: unknown }).code === "number"
    ? (value as { readonly code: number }).code
    : undefined;

describe("tool_search and tool_call", () => {
  it("searches the caller's role surface and unlocks matches", async () => {
    const notifier = makeNotifier();
    const exposure = new McpToolExposure({
      announceListChanged: notifier.notify,
    });
    const handler = searchHandler(exposure, "plan", "deferred");

    const result = (await Effect.runPromise(
      handler({ query: "" }, handlerContext),
    )) as ToolSearchResult;

    expect(result.mode).toBe("deferred");
    expect(new Set(namesOf(result.tools))).toStrictEqual(new Set(CORE_TOOLS.plan));

    // Mission tools are outside the plan role, so they are never discoverable.
    expect(namesOf(result.tools)).not.toContain("transition_mission");
    expect(notifier.calls()).toBe(1);
    expect(exposure.isListed(SESSION_ID, "list_missions", "deferred")).toBe(true);
  });

  it("returns inline schemas when the request negotiated deferred-proxy", async () => {
    const exposure = new McpToolExposure();
    const handler = searchHandler(exposure, "plan", "deferred-proxy");

    const result = (await Effect.runPromise(
      handler({ query: "create" }, handlerContext),
    )) as ToolSearchResult;

    expect(result.mode).toBe("deferred-proxy");
    if (result.mode !== "deferred-proxy") {
      throw new Error("expected a proxy result");
    }
    expect(namesOf(result.tools)).toStrictEqual(["create_mission"]);
    expect(result.tools[0]?.inputSchema).toBeDefined();
    expect(exposure.sessionCount).toBe(0);
  });

  it("runs the delegated tool and forwards its arguments", async () => {
    const harness = makeExecutor();

    const result = await callTool(harness.executor, "plan", "create_mission", {
      goal: "Ship the exposure slice",
      name: "Exposure",
    });

    expect(result).toMatchObject({ status: "awaiting_approval" });
    expect(harness.calls).toStrictEqual([
      {
        input: {
          input: { goal: "Ship the exposure slice", name: "Exposure" },
          workspaceId: WORKSPACE_ID,
        },
        method: "createMission",
      },
    ]);
  });

  it("refuses tools outside the caller's role before delegating", async () => {
    const harness = makeExecutor();

    const outcome = await callTool(harness.executor, "plan", "transition_mission", {
      to: "build",
    });

    expect(outcome).toBeInstanceOf(ToolCallError);
    expect((outcome as ToolCallError).message).toContain("transition_mission");
    expect(harness.calls).toStrictEqual([]);
  });

  it("refuses the discovery tools and unknown names", async () => {
    const harness = makeExecutor();

    const search = await callTool(harness.executor, "plan", TOOL_SEARCH, {
      query: "mission",
    });
    const selfCall = await callTool(harness.executor, "plan", TOOL_CALL, {
      arguments: {},
      name: "create_mission",
    });
    const unknown = await callTool(harness.executor, "plan", "teleport", {});

    expect(search).toBeInstanceOf(ToolCallError);
    expect(selfCall).toBeInstanceOf(ToolCallError);
    expect(unknown).toBeInstanceOf(ToolCallError);
    expect(harness.calls).toStrictEqual([]);
  });

  it("still applies McpToolAccess to the delegated call", async () => {
    const harness = makeExecutor();

    // The plan tool is registered, but a worker invocation may not run it.
    const outcome = await withDomain(harness.executor, "worker", (invoke) =>
      invoke("create_mission", { goal: "Sneak in", name: "Nope" }),
    );

    expect(errorCode(outcome)).toBe(ACCESS_DENIED_ERROR_CODE);
    expect(harness.calls).toStrictEqual([]);
  });

  it("reports a delegated parameter error without running the executor", async () => {
    const harness = makeExecutor();

    const outcome = await callTool(harness.executor, "plan", "create_mission", {
      goal: "Missing a name",
    });

    expect(outcome).toBeInstanceOf(ToolCallError);
    expect(harness.calls).toStrictEqual([]);
  });

  it("rejects a tool name the toolkit does not register", async () => {
    const harness = makeExecutor();

    const outcome = await withDomain(harness.executor, "plan", (invoke) =>
      invoke("complete_task", { summary: "not here" }),
    );

    expect(outcome).toBeInstanceOf(ToolCallError);
    expect((outcome as ToolCallError).message).toContain("complete_task");
  });
});
