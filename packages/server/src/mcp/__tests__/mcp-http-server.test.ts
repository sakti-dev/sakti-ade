import fs from "node:fs";
import http from "node:http";
import os from "node:os";
import path from "node:path";

import * as NodeHttpServer from "@effect/platform-node/NodeHttpServer";
import { Effect, Exit, Layer, ManagedRuntime, Scope } from "effect";
import type { Context } from "effect";
import { HttpRouter, HttpServer } from "effect/http";
import type { HttpServerRequest } from "effect/http";
import { afterEach, describe, expect, it } from "vite-plus/test";

import type { HistoryStore } from "../../history/history-store.ts";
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
import type { WorkspaceRowDto } from "../../protocol.ts";
import {
  defaultMcpBridgePath,
  mcpServersFor,
  startRuntime,
} from "../../runtime.ts";
import { MCP_BRIDGE_ENV } from "../acp-mcp-stdio-bridge.ts";
import { CORE_TOOLS } from "../mcp-tool-exposure.ts";
import {
  acceptsEventStream,
  createMcpHttpHandler,
  createMcpToolExposure,
  handleMcpHttpRequest,
  hasMcpToken,
  MCP_PATH,
  MCP_SERVER_NAME,
  MCP_SESSION_ID_HEADER,
  MCP_TOKEN_HEADER,
  MCP_TOOL_EXPOSURE_HEADER,
  MCP_UNAUTHORIZED_CODE,
  MCP_WORKSPACE_HEADER,
  MCP_WORKSPACE_REQUIRED_CODE,
  makeMcpToolExposure,
  parseExposureMode,
} from "../mcp-http-server.ts";
import type {
  McpListChangedAnnouncement,
  SaktiMcpToolExposure,
} from "../mcp-http-server.ts";

/**
 * `/mcp` over real HTTP.
 *
 * The endpoint is mounted the way the runtime mounts it — one
 * `handleMcpHttpRequest` route on an `HttpRouter`, backed by a handler built
 * once from `McpServer.layerHttp` over the permission-checking toolkits — and
 * driven with spec-shaped Streamable HTTP requests (session negotiation, SSE
 * `Accept`, JSON-RPC frames).
 */

const TOKEN = "mcp-http-test-token";

const MOCK_HARNESS_PATH = path.resolve(
  import.meta.dirname,
  "../../harness/mock-acp-harness.ts"
);

const PLAN_WORKSPACE = "proj:plan";
const MISSION_WORKSPACE = "proj:mission";
const WORKER_WORKSPACE = "proj:worker";
const PROJECT_ID = "proj";

const WORKSPACE_KINDS = new Map<string, "mission" | "plan" | "worker">([
  [PLAN_WORKSPACE, "plan"],
  [MISSION_WORKSPACE, "mission"],
  [WORKER_WORKSPACE, "worker"],
]);

/** Workspace lookup double: three ids, one per role. */
const historyStore = {
  getWorkspaceLocation: (workspaceId: string) => {
    const kind = WORKSPACE_KINDS.get(workspaceId);
    return Effect.succeed(
      kind === undefined
        ? null
        : {
            cwd: "/tmp/sakti-mcp-http-test",
            kind,
            projectId: PROJECT_ID,
            workspaceId,
          }
    );
  },
} as unknown as Context.Service.Shape<typeof HistoryStore>;

interface Calls {
  completeTask: CompleteTaskInput[];
  createMission: CreateMissionInput[];
  getMission: string[];
  launchWorkers: LaunchWorkersInput[];
  listMissions: number;
  manageTask: ManageTaskInput[];
  messageLeader: MessageLeaderInput[];
  messageWorker: MessageWorkerInput[];
  transitionMission: TransitionMissionInput[];
  updateTodos: UpdateTodosInput[];
}

const makeExecutor = (): {
  readonly calls: Calls;
  readonly executor: MissionToolExecutor;
} => {
  const calls: Calls = {
    completeTask: [],
    createMission: [],
    getMission: [],
    launchWorkers: [],
    listMissions: 0,
    manageTask: [],
    messageLeader: [],
    messageWorker: [],
    transitionMission: [],
    updateTodos: [],
  };
  const executor: MissionToolExecutor = {
    completeTask: (workspaceId, input) => {
      calls.completeTask.push(input);
      return Effect.succeed({ completed: true, workspaceId });
    },
    createMission: (_workspaceId, input) => {
      calls.createMission.push(input);
      return Effect.succeed({} as CreateMissionResult);
    },
    getMission: (workspaceId, missionId) => {
      calls.getMission.push(`${workspaceId}/${missionId}`);
      return Effect.succeed(null);
    },
    launchWorkers: (_workspaceId, input) => {
      calls.launchWorkers.push(input);
      return Effect.succeed({ runId: "run-1", taskCount: 1 } as LaunchWorkersResult);
    },
    listMissions: () => {
      calls.listMissions += 1;
      return Effect.succeed([]);
    },
    manageTask: (_workspaceId, input) => {
      calls.manageTask.push(input);
      return Effect.succeed({ taskId: input.taskId });
    },
    messageLeader: (_workspaceId, input) => {
      calls.messageLeader.push(input);
      return Effect.succeed({ kind: input.kind });
    },
    messageWorker: (_workspaceId, input) => {
      calls.messageWorker.push(input);
      return Effect.succeed({ taskId: input.taskId });
    },
    transitionMission: (workspaceId, input) => {
      calls.transitionMission.push(input);
      return Effect.succeed({ id: workspaceId } as WorkspaceRowDto);
    },
    orchestrationStatus: () => Effect.succeed("no active orchestration run"),
    updateTodos: (_workspaceId, input) => {
      calls.updateTodos.push(input);
      return Effect.succeed(input.todos);
    },
  };
  return { calls, executor };
};

interface JsonRpcFrame {
  readonly error?: { readonly code: number; readonly message: string };
  readonly id?: number | string | null;
  readonly result?: {
    readonly content?: readonly { readonly text?: string }[];
    readonly isError?: boolean;
    readonly serverInfo?: { readonly name?: string; readonly version?: string };
    readonly tools?: readonly { readonly name?: string }[];
  };
}

const parseFrames = (
  contentType: string | null,
  body: string
): readonly JsonRpcFrame[] => {
  if (body.length === 0) {
    return [];
  }
  if ((contentType ?? "").includes("text/event-stream")) {
    return body
      .split("\n")
      .filter((line) => line.startsWith("data:"))
      .map(
        (line) => JSON.parse(line.slice("data:".length).trim()) as JsonRpcFrame
      );
  }
  return [JSON.parse(body) as JsonRpcFrame];
};

interface PostOptions {
  readonly accept?: string;
  readonly exposure?: string | undefined;
  readonly sessionId?: string | undefined;
  readonly token?: string | undefined;
  readonly workspaceId?: string | undefined;
}

interface PostResult {
  readonly frames: readonly JsonRpcFrame[];
  readonly sessionId: string | undefined;
  readonly status: number;
}

/** POSTs one JSON-RPC frame and parses either framing back into frames. */
const post = async (
  baseUrl: string,
  body: unknown,
  options: PostOptions = {}
): Promise<PostResult> => {
  const response = await fetch(`${baseUrl}${MCP_PATH}`, {
    body: JSON.stringify(body),
    headers: {
      accept: options.accept ?? "application/json, text/event-stream",
      "content-type": "application/json",
      [MCP_TOKEN_HEADER]: options.token ?? TOKEN,
      ...(options.workspaceId === undefined
        ? {}
        : { [MCP_WORKSPACE_HEADER]: options.workspaceId }),
      ...(options.exposure === undefined
        ? {}
        : { [MCP_TOOL_EXPOSURE_HEADER]: options.exposure }),
      ...(options.sessionId === undefined
        ? {}
        : { "mcp-session-id": options.sessionId }),
    },
    method: "POST",
  });
  const text = await response.text();
  return {
    frames: parseFrames(response.headers.get("content-type"), text),
    sessionId: response.headers.get("mcp-session-id") ?? undefined,
    status: response.status,
  };
};

const initializeParams = {
  capabilities: {},
  clientInfo: { name: "sakti-mcp-http-test", version: "1.0.0" },
  protocolVersion: "2025-06-18",
};

/** Opens a Streamable HTTP session for `workspaceId` and returns its id. */
const openSession = async (
  baseUrl: string,
  workspaceId: string,
  exposure?: string
): Promise<string> => {
  const initialized = await post(
    baseUrl,
    { id: 1, jsonrpc: "2.0", method: "initialize", params: initializeParams },
    { exposure, workspaceId }
  );
  expect(initialized.status).toBe(200);
  expect(initialized.frames[0]?.result?.serverInfo?.name).toBe(MCP_SERVER_NAME);
  const { sessionId } = initialized;
  if (sessionId === undefined) {
    throw new Error("initialize did not open an MCP session");
  }
  const acknowledged = await post(
    baseUrl,
    { jsonrpc: "2.0", method: "notifications/initialized" },
    { exposure, sessionId, workspaceId }
  );
  expect(acknowledged.status).toBe(202);
  return sessionId;
};

const listTools = async (
  baseUrl: string,
  workspaceId: string,
  sessionId: string,
  exposure?: string
): Promise<readonly string[]> => {
  const listed = await post(
    baseUrl,
    { id: 2, jsonrpc: "2.0", method: "tools/list" },
    { exposure, sessionId, workspaceId }
  );
  expect(listed.status).toBe(200);
  return (listed.frames[0]?.result?.tools ?? []).map((tool) => tool.name ?? "");
};

const callTool = async (
  baseUrl: string,
  input: {
    readonly args: Record<string, unknown>;
    readonly exposure?: string | undefined;
    readonly name: string;
    readonly sessionId: string;
    readonly workspaceId: string;
  }
): Promise<JsonRpcFrame> => {
  const called = await post(
    baseUrl,
    {
      id: 3,
      jsonrpc: "2.0",
      method: "tools/call",
      params: { arguments: input.args, name: input.name },
    },
    {
      exposure: input.exposure,
      sessionId: input.sessionId,
      workspaceId: input.workspaceId,
    }
  );
  expect(called.status).toBe(200);
  const [frame] = called.frames;
  if (frame === undefined) {
    throw new Error("tools/call returned no JSON-RPC frame");
  }
  return frame;
};

/** JSON payload a `tools/call` frame carries, decoded from its text part. */
const toolPayload = (frame: JsonRpcFrame): unknown => {
  const text = frame.result?.content?.[0]?.text ?? "";
  return JSON.parse(text);
};

/** Opens `GET /mcp` for one session and keeps reading until `isDone` hits. */
const readSessionStream = async (
  baseUrl: string,
  input: {
    readonly isDone: (text: string) => boolean;
    readonly sessionId: string;
    readonly workspaceId: string;
  }
): Promise<string> => {
  const controller = new AbortController();
  const response = await fetch(`${baseUrl}${MCP_PATH}`, {
    headers: {
      accept: "text/event-stream",
      [MCP_SESSION_ID_HEADER]: input.sessionId,
      [MCP_TOKEN_HEADER]: TOKEN,
      [MCP_WORKSPACE_HEADER]: input.workspaceId,
    },
    method: "GET",
    signal: controller.signal,
  });
  expect(response.status).toBe(200);
  const reader = response.body?.getReader();
  if (reader === undefined) {
    controller.abort();
    throw new Error("GET /mcp returned no stream");
  }
  const decoder = new TextDecoder();
  const drain = async (text: string): Promise<string> => {
    if (input.isDone(text)) {
      return text;
    }
    const chunk = await reader.read();
    if (chunk.done === true) {
      throw new Error(`SSE stream closed before matching: ${text}`);
    }
    return drain(text + decoder.decode(chunk.value));
  };
  try {
    return await drain("");
  } finally {
    await reader.cancel();
    controller.abort();
  }
};

interface Harness {
  readonly calls: Calls;
  readonly url: string;
  readonly stop: () => Promise<void>;
}

/**
 * Fresh server + MCP transport per test, so each case gets its own session
 * registry.
 *
 * The `McpServer.layerHttp` handler is built once — exactly as the runtime
 * builds it — inside a scope that lives until `stop`; rebuilding it per
 * request would drop every negotiated session.
 */
const startHarness = async (
  options: { readonly exposure?: SaktiMcpToolExposure } = {}
): Promise<Harness> => {
  const { calls, executor } = makeExecutor();
  const transportScope = Effect.runSync(Scope.make());
  const streamable = await Effect.runPromise(
    createMcpHttpHandler({
      ...(options.exposure === undefined
        ? {}
        : { exposure: options.exposure }),
      historyStore,
      missionTools: executor,
      token: TOKEN,
    }).pipe(Effect.provideService(Scope.Scope, transportScope))
  );
  const runtime = ManagedRuntime.make(
    HttpRouter.serve(
      HttpRouter.add(
        "*",
        MCP_PATH,
        (request: HttpServerRequest.HttpServerRequest) =>
          handleMcpHttpRequest({
            ...(options.exposure === undefined
              ? {}
              : { exposure: options.exposure }),
            historyStore,
            missionTools: executor,
            request,
            streamable,
            token: TOKEN,
          })
      ),
      { disableListenLog: true, disableLogger: true }
    ).pipe(
      Layer.provideMerge(
        NodeHttpServer.layer(() => http.createServer(), {
          host: "127.0.0.1",
          port: 0,
        })
      )
    )
  );
  const address = await runtime.runPromise(
    HttpServer.HttpServer.pipe(Effect.map((server) => server.address))
  );
  const port = address._tag === "UnixPathAddress" ? 0 : address.port;
  return {
    calls,
    stop: async () => {
      await runtime.dispose();
      await Effect.runPromise(Scope.close(transportScope, Exit.void));
    },
    url: `http://127.0.0.1:${port}`,
  };
};

describe("McpServer.layerHttp at /mcp", () => {
  it("negotiates a session, lists only the caller's role tools, and executes them", async () => {
    const harness = await startHarness();
    try {
      const planSession = await openSession(harness.url, PLAN_WORKSPACE);
      expect(
        await listTools(harness.url, PLAN_WORKSPACE, planSession)
      ).toStrictEqual(["create_mission", "list_missions", "get_mission", "explore"]);

      const proposed = await callTool(harness.url, {
        args: { goal: "Ship the http server", name: "Http server" },
        name: "create_mission",
        sessionId: planSession,
        workspaceId: PLAN_WORKSPACE,
      });
      expect(proposed.error).toBeUndefined();
      expect(proposed.result?.isError).not.toBe(true);
      expect((proposed.result?.content ?? []).length).toBeGreaterThan(0);
      // The handler ran against the workspace the request was scoped to.
      expect(harness.calls.createMission).toStrictEqual([
        { goal: "Ship the http server", name: "Http server" },
      ]);

      const missionSession = await openSession(harness.url, MISSION_WORKSPACE);
      expect(
        await listTools(harness.url, MISSION_WORKSPACE, missionSession)
      ).toStrictEqual([
        "transition_mission",
        "launch_workers",
        "message_worker",
        "manage_task",
        "orchestration_status",
        "explore",
      ]);

      // The Contract Freeze hand-off round-trips through `McpServer` with the
      // frozen summary, files, and refined slices intact.
      const launched = await callTool(harness.url, {
        args: {
          contractFiles: ["src/contracts/api.ts"],
          contractSummary: "Slices share the frozen ApiDto.",
          edges: [{ fromKey: "db", toKey: "api" }],
          tasks: [
            {
              description: "Implement the API slice.",
              key: "api",
              title: "API slice",
              todos: ["Add route", "Add handler test"],
            },
          ],
        },
        name: "launch_workers",
        sessionId: missionSession,
        workspaceId: MISSION_WORKSPACE,
      });
      expect(launched.error).toBeUndefined();
      expect(launched.result?.isError).not.toBe(true);
      expect(harness.calls.launchWorkers).toStrictEqual([
        {
          contractFiles: ["src/contracts/api.ts"],
          contractSummary: "Slices share the frozen ApiDto.",
          edges: [{ fromKey: "db", toKey: "api" }],
          tasks: [
            {
              description: "Implement the API slice.",
              key: "api",
              title: "API slice",
              todos: ["Add route", "Add handler test"],
            },
          ],
        },
      ]);

      const workerSession = await openSession(harness.url, WORKER_WORKSPACE);
      expect(
        await listTools(harness.url, WORKER_WORKSPACE, workerSession)
      ).toStrictEqual(["message_leader", "complete_task", "update_todos"]);

      const completed = await callTool(harness.url, {
        args: { summary: "Done" },
        name: "complete_task",
        sessionId: workerSession,
        workspaceId: WORKER_WORKSPACE,
      });
      expect(completed.error).toBeUndefined();
      expect(harness.calls.completeTask).toStrictEqual([
        { summary: "Done", workspaceId: WORKER_WORKSPACE },
      ]);

      // The worker's live checklist travels through the same role-scoped call.
      const todos = [
        { content: "read the schema", status: "completed" },
        { content: "write the handler", status: "in_progress" },
      ];
      const updated = await callTool(harness.url, {
        args: { todos },
        name: "update_todos",
        sessionId: workerSession,
        workspaceId: WORKER_WORKSPACE,
      });
      expect(updated.error).toBeUndefined();
      expect(updated.result?.isError).not.toBe(true);
      expect(harness.calls.updateTodos).toStrictEqual([
        { todos, workspaceId: WORKER_WORKSPACE },
      ]);
    } finally {
      await harness.stop();
    }
  });

  it("rejects a tool outside the caller's role instead of running its handler", async () => {
    const harness = await startHarness();
    try {
      const planSession = await openSession(harness.url, PLAN_WORKSPACE);
      // A Mission tool from a Plan session: hidden from `tools/list` and
      // refused on `tools/call`, so the executor never sees it.
      const hidden = await callTool(harness.url, {
        args: { to: "build" },
        name: "transition_mission",
        sessionId: planSession,
        workspaceId: PLAN_WORKSPACE,
      });
      expect(hidden.result?.isError).not.toBe(true);
      expect(hidden.error?.code).toBeDefined();
      expect(hidden.error?.message ?? "").toContain("transition_mission");
      expect(harness.calls.transitionMission).toStrictEqual([]);

      const missionSession = await openSession(harness.url, MISSION_WORKSPACE);
      const delegation = await callTool(harness.url, {
        args: { goal: "nope", name: "nope" },
        name: "create_mission",
        sessionId: missionSession,
        workspaceId: MISSION_WORKSPACE,
      });
      expect(delegation.error?.code).toBeDefined();
      expect(harness.calls.createMission).toStrictEqual([]);
    } finally {
      await harness.stop();
    }
  });

  it("answers 401 for a bad token and 400 for a missing or unknown workspace", async () => {
    const harness = await startHarness();
    try {
      const unauthorized = await post(
        harness.url,
        { id: 1, jsonrpc: "2.0", method: "tools/list" },
        { token: "wrong-token", workspaceId: PLAN_WORKSPACE }
      );
      expect(unauthorized.status).toBe(401);
      expect(unauthorized.frames[0]?.error?.code).toBe(MCP_UNAUTHORIZED_CODE);

      const unscoped = await post(harness.url, {
        id: 1,
        jsonrpc: "2.0",
        method: "tools/list",
      });
      expect(unscoped.status).toBe(400);
      expect(unscoped.frames[0]?.error?.code).toBe(MCP_WORKSPACE_REQUIRED_CODE);

      const unknownWorkspace = await post(
        harness.url,
        { id: 1, jsonrpc: "2.0", method: "tools/list" },
        { workspaceId: "proj:missing" }
      );
      expect(unknownWorkspace.status).toBe(400);
      expect(unknownWorkspace.frames[0]?.error?.code).toBe(
        MCP_WORKSPACE_REQUIRED_CODE
      );

      // The stateless fallback shares the same gate.
      const stateless = await post(
        harness.url,
        { id: 1, jsonrpc: "2.0", method: "tools/list" },
        {
          accept: "application/json",
          token: "wrong-token",
          workspaceId: PLAN_WORKSPACE,
        }
      );
      expect(stateless.status).toBe(401);
    } finally {
      await harness.stop();
    }
  });

  it("streams SSE on GET and keeps the stateless JSON-RPC framing for plain POSTs", async () => {
    const harness = await startHarness();
    try {
      const controller = new AbortController();
      const stream = await fetch(`${harness.url}${MCP_PATH}`, {
        headers: {
          accept: "text/event-stream",
          [MCP_TOKEN_HEADER]: TOKEN,
          [MCP_WORKSPACE_HEADER]: PLAN_WORKSPACE,
        },
        method: "GET",
        signal: controller.signal,
      });
      try {
        expect(stream.status).toBe(200);
        expect(stream.headers.get("content-type")).toContain(
          "text/event-stream"
        );
        const reader = stream.body?.getReader();
        const first = await reader?.read();
        expect(new TextDecoder().decode(first?.value)).toContain(
          ": sakti /mcp stream open"
        );
        await reader?.cancel();
      } finally {
        controller.abort();
      }

      // Harnesses that POST `application/json` and read one JSON body keep the
      // pre-`layerHttp` framing, including `server/discover` probes.
      const legacy = await post(
        harness.url,
        { id: 9, jsonrpc: "2.0", method: "tools/list" },
        { accept: "application/json", workspaceId: PLAN_WORKSPACE }
      );
      expect(legacy.status).toBe(200);
      expect(
        (legacy.frames[0]?.result?.tools ?? []).map((tool) => tool.name)
      ).toStrictEqual(["create_mission", "list_missions", "get_mission", "explore"]);

      const discover = await post(
        harness.url,
        { id: 10, jsonrpc: "2.0", method: "server/discover" },
        { accept: "application/json", workspaceId: PLAN_WORKSPACE }
      );
      expect(discover.status).toBe(200);
      expect(discover.frames[0]?.error?.code).toBe(-32_601);
    } finally {
      await harness.stop();
    }
  });
});

describe("/mcp through the runtime", () => {
  it("serves a Streamable HTTP session from the wired chat server", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-mcp-http-rt-"));
    const projectRoot = path.join(dir, "repo");
    fs.mkdirSync(projectRoot);
    const scope = Effect.runSync(Scope.make());
    const runtime = await Effect.runPromise(
      startRuntime({
        dbPath: path.join(dir, "history.sqlite3"),
        harnessScriptPath: MOCK_HARNESS_PATH,
        token: TOKEN,
      }).pipe(Scope.provide(scope))
    );
    try {
      const registered = await fetch(`${runtime.httpUrl}/projects`, {
        body: JSON.stringify({ rootPath: projectRoot }),
        headers: {
          authorization: `Bearer ${TOKEN}`,
          "content-type": "application/json",
        },
        method: "POST",
      });
      expect(registered.status).toBe(201);
      const created = (await registered.json()) as {
        readonly project: { readonly id: string };
      };
      // The runtime installs the layerHttp handler before advertising `/mcp`,
      // so a real workspace negotiates a session and sees its own role tools.
      const workspaceId = `${created.project.id}:plan`;
      const sessionId = await openSession(runtime.httpUrl, workspaceId);
      expect(await listTools(runtime.httpUrl, workspaceId, sessionId)).toStrictEqual([
        "create_mission",
        "list_missions",
        "get_mission",
        "explore",
      ]);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});

describe("exposure strategies over /mcp", () => {
  it("lists only the direct tools in deferred mode and announces list changes", async () => {
    const harness = await startHarness();
    try {
      const planSession = await openSession(
        harness.url,
        PLAN_WORKSPACE,
        "deferred"
      );
      expect(
        await listTools(harness.url, PLAN_WORKSPACE, planSession, "deferred")
      ).toStrictEqual([
        "create_mission",
        "list_missions",
        "get_mission",
        "explore",
        "tool_search",
      ]);

      // The harness holds the session's notification channel open while it
      // searches, which is where `notifications/tools/list_changed` lands.
      const stream = readSessionStream(harness.url, {
        isDone: (text) => text.includes("notifications/tools/list_changed"),
        sessionId: planSession,
        workspaceId: PLAN_WORKSPACE,
      });
      const searched = await callTool(harness.url, {
        args: { query: "" },
        exposure: "deferred",
        name: "tool_search",
        sessionId: planSession,
        workspaceId: PLAN_WORKSPACE,
      });
      expect(searched.error).toBeUndefined();
      const result = toolPayload(searched) as {
        readonly mode: string;
        readonly tools: readonly { readonly name: string }[];
      };
      expect(result.mode).toBe("deferred");
      expect(result.tools.map((tool) => tool.name)).toStrictEqual([
        "create_mission",
        "explore",
        "get_mission",
        "list_missions",
      ]);
      expect(await stream).toContain("notifications/tools/list_changed");

      // Discovery never adds clutter: the listing stays at the direct set, and
      // every unlocked tool is callable straight away.
      expect(
        await listTools(harness.url, PLAN_WORKSPACE, planSession, "deferred")
      ).toStrictEqual([
        "create_mission",
        "list_missions",
        "get_mission",
        "explore",
        "tool_search",
      ]);
      const proposed = await callTool(harness.url, {
        args: { goal: "Defer the surface", name: "Deferred" },
        exposure: "deferred",
        name: "create_mission",
        sessionId: planSession,
        workspaceId: PLAN_WORKSPACE,
      });
      expect(proposed.error).toBeUndefined();
      expect(harness.calls.createMission).toStrictEqual([
        { goal: "Defer the surface", name: "Deferred" },
      ]);
    } finally {
      await harness.stop();
    }
  });

  it("proxies calls through tool_call in deferred-proxy mode within the byte budget", async () => {
    const harness = await startHarness();
    try {
      const planSession = await openSession(
        harness.url,
        PLAN_WORKSPACE,
        "deferred-proxy"
      );
      expect(
        await listTools(
          harness.url,
          PLAN_WORKSPACE,
          planSession,
          "deferred-proxy"
        )
      ).toStrictEqual([
        "create_mission",
        "list_missions",
        "get_mission",
        "explore",
        "tool_search",
        "tool_call",
      ]);

      const searched = await callTool(harness.url, {
        args: { query: "" },
        exposure: "deferred-proxy",
        name: "tool_search",
        sessionId: planSession,
        workspaceId: PLAN_WORKSPACE,
      });
      expect(searched.error).toBeUndefined();
      const result = toolPayload(searched) as {
        readonly bytes: number;
        readonly mode: string;
        readonly tools: readonly {
          readonly inputSchema?: Record<string, unknown>;
          readonly name: string;
        }[];
      };
      expect(result.mode).toBe("deferred-proxy");
      expect(result.tools.map((tool) => tool.name)).toStrictEqual([
        "create_mission",
        "explore",
        "get_mission",
        "list_missions",
      ]);
      // Antigravity truncates inline MCP results around 10 KB, so the packed
      // schemas must stay under the advertised 8 KB budget.
      expect(
        new TextEncoder().encode(JSON.stringify(result.tools)).byteLength
      ).toBeLessThanOrEqual(8000);
      expect(result.bytes).toBeLessThanOrEqual(8000);
      expect(result.tools[0]?.inputSchema).toBeDefined();

      const proxied = await callTool(harness.url, {
        args: {
          arguments: { goal: "Proxy the surface", name: "Proxied" },
          name: "create_mission",
        },
        exposure: "deferred-proxy",
        name: "tool_call",
        sessionId: planSession,
        workspaceId: PLAN_WORKSPACE,
      });
      expect(proxied.error).toBeUndefined();
      expect(proxied.result?.isError).not.toBe(true);
      expect(harness.calls.createMission).toStrictEqual([
        { goal: "Proxy the surface", name: "Proxied" },
      ]);

      // A proxied call is still an `McpToolAccess` call: a Plan session cannot
      // reach a Mission tool, and the executor never sees it.
      const refused = await callTool(harness.url, {
        args: { arguments: { to: "build" }, name: "transition_mission" },
        exposure: "deferred-proxy",
        name: "tool_call",
        sessionId: planSession,
        workspaceId: PLAN_WORKSPACE,
      });
      expect(
        refused.error?.message ?? refused.result?.content?.[0]?.text ?? ""
      ).toContain("transition_mission");
      expect(harness.calls.transitionMission).toStrictEqual([]);
    } finally {
      await harness.stop();
    }
  });

  it("keeps the full surface and hides the discovery tools by default", async () => {
    const harness = await startHarness();
    try {
      const missionSession = await openSession(harness.url, MISSION_WORKSPACE);
      expect(
        await listTools(harness.url, MISSION_WORKSPACE, missionSession)
      ).toStrictEqual([
        "transition_mission",
        "launch_workers",
        "message_worker",
        "manage_task",
        "orchestration_status",
        "explore",
      ]);
      // `tool_search` is registered but hidden, so naming it is refused.
      const hidden = await callTool(harness.url, {
        args: { query: "" },
        name: "tool_search",
        sessionId: missionSession,
        workspaceId: MISSION_WORKSPACE,
      });
      expect(hidden.error?.code).toBeDefined();
      expect(hidden.result?.isError).not.toBe(true);
    } finally {
      await harness.stop();
    }
  });
});

describe("exposure state", () => {
  it("shares the injected state with the route handler and its session", async () => {
    const state = createMcpToolExposure();
    expect(makeMcpToolExposure).toBe(createMcpToolExposure);
    const announced: McpListChangedAnnouncement[] = [];
    const unsubscribe = state.bus.subscribe((announcement) => {
      announced.push(announcement);
    });
    const harness = await startHarness({ exposure: state });
    try {
      const planSession = await openSession(
        harness.url,
        PLAN_WORKSPACE,
        "deferred"
      );
      await callTool(harness.url, {
        args: { query: "" },
        exposure: "deferred",
        name: "tool_search",
        sessionId: planSession,
        workspaceId: PLAN_WORKSPACE,
      });
      // The announcer resolved the request's session, and its unlock landed in
      // the same LRU the route handler's SSE streams filter on.
      expect(announced).toStrictEqual([
        {
          method: "notifications/tools/list_changed",
          sessionId: planSession,
        },
      ]);
      expect(state.exposure.isListed(planSession, "create_mission", "deferred")).toBe(
        true
      );
      expect(state.exposure.isListed(planSession, "transition_mission", "deferred")).toBe(
        false
      );
    } finally {
      unsubscribe();
      await harness.stop();
    }
  });

  it("only exposes the role's own tools through the catalog", async () => {
    const state = createMcpToolExposure();
    const result = await Effect.runPromise(
      state.exposure.search(PLAN_WORKSPACE, "", {
        allowedTools: CORE_TOOLS.plan,
        mode: "deferred",
      })
    );
    if (result.mode !== "deferred") {
      throw new Error("expected a deferred result");
    }
    expect(new Set(result.tools.map((tool) => tool.name))).toStrictEqual(
      new Set(CORE_TOOLS.plan)
    );
  });
});

describe("mcpServersFor", () => {
  const CODEDB_COMMAND = "/usr/local/bin/codedb";
  const repoDirs: string[] = [];

  /** A workspace root holding `count` TypeScript files. */
  const makeRepo = (count: number): string => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-mcp-codedb-"));
    repoDirs.push(dir);
    const names = Array.from({ length: count }, (_, index) => `mod-${index}.ts`);
    for (const name of names) {
      fs.writeFileSync(path.join(dir, name), "export {};\n");
    }
    return dir;
  };

  afterEach(() => {
    while (repoDirs.length > 0) {
      const dir = repoDirs.pop();
      if (dir !== undefined) {
        fs.rmSync(dir, { force: true, recursive: true });
      }
    }
  });

  it("advertises the Streamable HTTP endpoint with token and workspace headers", () => {
    expect(
      mcpServersFor({ endpoint: "http://127.0.0.1:4321", token: TOKEN, workspaceId: PLAN_WORKSPACE })
    ).toStrictEqual([
      {
        headers: [
          { name: "x-sakti-token", value: TOKEN },
          { name: "x-sakti-workspace-id", value: PLAN_WORKSPACE },
        ],
        name: "sakti",
        type: "http",
        url: "http://127.0.0.1:4321/mcp",
      },
    ]);
  });

  it("attaches the exposure header only when a strategy was configured", () => {
    const [deferred] = mcpServersFor({
      endpoint: "http://127.0.0.1:4321",
      exposure: "deferred-proxy",
      token: TOKEN,
      workspaceId: PLAN_WORKSPACE,
    });
    expect(deferred).toMatchObject({
      headers: [
        { name: "x-sakti-token", value: TOKEN },
        { name: "x-sakti-workspace-id", value: PLAN_WORKSPACE },
        { name: MCP_TOOL_EXPOSURE_HEADER, value: "deferred-proxy" },
      ],
      type: "http",
    });
  });

  it("spawns the stdio bridge for harnesses without HTTP MCP support", () => {
    const [served] = mcpServersFor({
      endpoint: "http://127.0.0.1:4321",
      exposure: "deferred",
      token: TOKEN,
      transport: "stdio",
      workspaceId: MISSION_WORKSPACE,
    });
    expect(served).toStrictEqual({
      args: [defaultMcpBridgePath()],
      command: process.execPath,
      env: {
        [MCP_BRIDGE_ENV.endpoint]: "http://127.0.0.1:4321/mcp",
        [MCP_BRIDGE_ENV.token]: TOKEN,
        [MCP_BRIDGE_ENV.toolExposure]: "deferred",
        [MCP_BRIDGE_ENV.workspaceId]: MISSION_WORKSPACE,
      },
      name: "sakti",
      type: "stdio",
    });
    expect(defaultMcpBridgePath().endsWith("acp-mcp-stdio-bridge.ts")).toBe(
      true
    );
  });

  it("emits nothing before the HTTP server knows its port", () => {
    expect(
      mcpServersFor({ endpoint: "", token: TOKEN, workspaceId: PLAN_WORKSPACE })
    ).toStrictEqual([]);
  });

  it("appends codedb for a workspace that holds a repository", () => {
    const workspaceCwd = makeRepo(8);

    expect(
      mcpServersFor({
        codedbCommand: CODEDB_COMMAND,
        endpoint: "http://127.0.0.1:4321",
        token: TOKEN,
        workspaceCwd,
        workspaceId: PLAN_WORKSPACE,
      })
    ).toStrictEqual([
      {
        headers: [
          { name: "x-sakti-token", value: TOKEN },
          { name: "x-sakti-workspace-id", value: PLAN_WORKSPACE },
        ],
        name: "sakti",
        type: "http",
        url: "http://127.0.0.1:4321/mcp",
      },
      {
        args: [workspaceCwd, "mcp"],
        command: CODEDB_COMMAND,
        name: "codedb",
        type: "stdio",
      },
    ]);
  });

  it("leaves a workspace below the code-file minimum on the sakti server alone", () => {
    const workspaceCwd = makeRepo(7);

    expect(
      mcpServersFor({
        codedbCommand: CODEDB_COMMAND,
        endpoint: "http://127.0.0.1:4321",
        token: TOKEN,
        workspaceCwd,
        workspaceId: MISSION_WORKSPACE,
      })
    ).toHaveLength(1);
  });

  it("keeps callers that omit the workspace root byte-identical", () => {
    expect(
      mcpServersFor({
        codedbCommand: CODEDB_COMMAND,
        endpoint: "http://127.0.0.1:4321",
        token: TOKEN,
        workspaceId: PLAN_WORKSPACE,
      })
    ).toStrictEqual([
      {
        headers: [
          { name: "x-sakti-token", value: TOKEN },
          { name: "x-sakti-workspace-id", value: PLAN_WORKSPACE },
        ],
        name: "sakti",
        type: "http",
        url: "http://127.0.0.1:4321/mcp",
      },
    ]);
  });

  it("attaches codedb next to the stdio bridge without touching it", () => {
    const workspaceCwd = makeRepo(9);
    const servers = mcpServersFor({
      codedbCommand: CODEDB_COMMAND,
      endpoint: "http://127.0.0.1:4321",
      token: TOKEN,
      transport: "stdio",
      workspaceCwd,
      workspaceId: WORKER_WORKSPACE,
    });

    expect(servers.map((server) => server.name)).toStrictEqual([
      "sakti",
      "codedb",
    ]);
    expect(servers[0]).toStrictEqual({
      args: [defaultMcpBridgePath()],
      command: process.execPath,
      env: {
        [MCP_BRIDGE_ENV.endpoint]: "http://127.0.0.1:4321/mcp",
        [MCP_BRIDGE_ENV.token]: TOKEN,
        [MCP_BRIDGE_ENV.workspaceId]: WORKER_WORKSPACE,
      },
      name: "sakti",
      type: "stdio",
    });
    expect(servers[1]).toStrictEqual({
      args: [workspaceCwd, "mcp"],
      command: CODEDB_COMMAND,
      name: "codedb",
      type: "stdio",
    });
  });
});

describe("mcp-http-server helpers", () => {
  it("defaults the exposure header to full and accepts the deferred modes", () => {
    expect(parseExposureMode(undefined)).toBe("full");
    expect(parseExposureMode("bogus")).toBe("full");
    expect(parseExposureMode("deferred")).toBe("deferred");
    expect(parseExposureMode(" Deferred-Proxy ")).toBe("deferred-proxy");
  });

  it("accepts the Sakti token from either header and requires SSE in Accept", () => {
    expect(hasMcpToken({ [MCP_TOKEN_HEADER]: TOKEN }, TOKEN)).toBe(true);
    expect(hasMcpToken({ authorization: `Bearer ${TOKEN}` }, TOKEN)).toBe(true);
    expect(hasMcpToken({ authorization: "Basic abc" }, TOKEN)).toBe(false);
    expect(hasMcpToken({}, TOKEN)).toBe(false);

    expect(acceptsEventStream("application/json, text/event-stream")).toBe(
      true
    );
    expect(acceptsEventStream("application/json")).toBe(false);
    expect(acceptsEventStream(undefined)).toBe(false);
  });

  it("publishes the header and path names the harnesses send", () => {
    expect(MCP_TOOL_EXPOSURE_HEADER).toBe("x-sakti-tool-exposure");
    expect(MCP_PATH).toBe("/mcp");
  });
});
