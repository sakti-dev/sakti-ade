import { Effect } from "effect";

import { missionError } from "../mission/mission-service.ts";
import type { McpWorkspaceKind, MissionToolExecutor } from "../mission/mission-service.ts";
import type {
  TaskEdgeInput,
  TaskEdgeKind,
  TaskRole,
  TaskSpecInput,
} from "../orchestration/dag-graph.ts";
import type { TaskTodoItemDto } from "../protocol.ts";
import { findTool, toolsForKind } from "./tools.ts";

/**
 * Streamable HTTP `/mcp` JSON-RPC handling for the built-in Sakti tools.
 * Harnesses probe with `server/discover` before `initialize`, so unknown
 * methods answer `-32601 Method not found` gracefully instead of failing the
 * connection.
 */

export const MCP_PROTOCOL_VERSION = "2025-06-18";

export const JSON_RPC_METHOD_NOT_FOUND = -32_601;
export const JSON_RPC_INVALID_PARAMS = -32_602;
export const JSON_RPC_PARSE_ERROR = -32_700;
export const JSON_RPC_UNAUTHORIZED = -32_001;

type JsonRpcId = string | number | null;

interface JsonRpcRequest {
  readonly jsonrpc?: string;
  readonly id?: JsonRpcId;
  readonly method?: string;
  readonly params?: unknown;
}

export type McpReply =
  | {
      readonly kind: "result";
      readonly id: JsonRpcId;
      readonly result: unknown;
    }
  | {
      readonly kind: "error";
      readonly id: JsonRpcId;
      readonly code: number;
      readonly message: string;
    }
  /** Notification: HTTP 202 with no body. */
  | { readonly kind: "accepted" };

const asRecord = (value: unknown): Record<string, unknown> =>
  typeof value === "object" && value !== null ? (value as Record<string, unknown>) : {};

const optionalString = (value: unknown): string | undefined =>
  typeof value === "string" && value.trim().length > 0 ? value : undefined;

const toolResult = (id: JsonRpcId, payload: unknown): McpReply => ({
  id,
  kind: "result",
  result: {
    content: [{ text: JSON.stringify(payload, null, 2), type: "text" }],
  },
});

const toolError = (id: JsonRpcId, message: string): McpReply => ({
  id,
  kind: "result",
  result: {
    content: [{ text: message, type: "text" }],
    isError: true,
  },
});

/** Malformed tool arguments: a protocol error, not a tool-level failure. */
const invalidParams = (id: JsonRpcId, message: string): McpReply => ({
  code: JSON_RPC_INVALID_PARAMS,
  id,
  kind: "error",
  message,
});

/**
 * Argument parsing for the orchestration tools. Every parser returns either
 * the narrowed value or the exact field path that failed, so `tools/call`
 * answers `-32602` with a message the harness can act on.
 */
type ParseResult<T> =
  | { readonly ok: true; readonly value: T }
  | { readonly ok: false; readonly message: string };

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

const isTaskRole = (value: unknown): value is TaskRole =>
  value === "contract" || value === "worker" || value === "wire" || value === "verify";

const isTaskEdgeKind = (value: unknown): value is TaskEdgeKind =>
  value === "depends_on" || value === "contract_data";

/** Decodes one list of non-empty strings, e.g. `ownedPaths` or `todos`. */
const parseStringList = (
  value: unknown,
  path: string,
  expectation: string,
): ParseResult<readonly string[] | undefined> => {
  if (value === undefined) {
    return { ok: true, value: undefined };
  }
  if (!Array.isArray(value)) {
    return { message: `${path} must be an array of ${expectation}`, ok: false };
  }
  const paths: string[] = [];
  for (const [index, entry] of value.entries()) {
    const parsed = optionalString(entry);
    if (parsed === undefined) {
      return { message: `${path}[${index}] must be a non-empty string`, ok: false };
    }
    paths.push(parsed);
  }
  return { ok: true, value: paths };
};

const isTaskTodoStatus = (value: unknown): value is TaskTodoItemDto["status"] =>
  value === "pending" || value === "in_progress" || value === "completed";

/** Decodes one `update_todos` / `TaskSpec.todos` list of `{ content, status }`. */
const parseTodoItems = (
  value: unknown,
  path: string,
): ParseResult<readonly TaskTodoItemDto[] | undefined> => {
  if (value === undefined) {
    return { ok: true, value: undefined };
  }
  if (!Array.isArray(value)) {
    return { message: `${path} must be an array of { content, status } objects`, ok: false };
  }
  const todos: TaskTodoItemDto[] = [];
  for (const [index, entry] of value.entries()) {
    const entryPath = `${path}[${index}]`;
    if (!isRecord(entry)) {
      return { message: `${entryPath} must be an object`, ok: false };
    }
    const content = optionalString(entry.content);
    if (content === undefined) {
      return { message: `${entryPath}.content must be a non-empty string`, ok: false };
    }
    const { status } = entry;
    if (!isTaskTodoStatus(status)) {
      return {
        message: `${entryPath}.status must be "pending" | "in_progress" | "completed"`,
        ok: false,
      };
    }
    todos.push({ content, status });
  }
  return { ok: true, value: todos };
};

const parseOwnedPaths = (
  value: unknown,
  path: string,
): ParseResult<readonly string[] | undefined> =>
  parseStringList(value, path, "repo-relative paths");

const parseNullableString = (
  value: unknown,
  path: string,
): ParseResult<string | null | undefined> => {
  if (value === undefined || value === null) {
    return { ok: true, value };
  }
  if (typeof value !== "string") {
    return { message: `${path} must be a string`, ok: false };
  }
  return { ok: true, value };
};

/** Decodes an optional `maxRetries`, rejecting fractional or negative counts. */
const parseMaxRetries = (value: unknown, path: string): ParseResult<number | undefined> => {
  if (value === undefined) {
    return { ok: true, value: undefined };
  }
  if (typeof value !== "number" || !Number.isInteger(value) || value < 0) {
    return { message: `${path} must be a non-negative integer`, ok: false };
  }
  return { ok: true, value };
};

const parseTaskSpec = (value: unknown, path: string): ParseResult<TaskSpecInput> => {
  if (!isRecord(value)) {
    return { message: `${path} must be an object`, ok: false };
  }
  const key = optionalString(value.key);
  if (key === undefined) {
    return { message: `${path}.key must be a non-empty string`, ok: false };
  }
  const title = optionalString(value.title);
  if (title === undefined) {
    return { message: `${path}.title must be a non-empty string`, ok: false };
  }
  const description = optionalString(value.description);
  if (description === undefined) {
    return { message: `${path}.description must be a non-empty string`, ok: false };
  }

  const { role } = value;
  if (role !== undefined && !isTaskRole(role)) {
    return {
      message: `${path}.role must be "contract" | "worker" | "wire" | "verify"`,
      ok: false,
    };
  }

  const ownedPaths = parseStringList(
    value.ownedPaths,
    `${path}.ownedPaths`,
    "repo-relative paths",
  );
  if (!ownedPaths.ok) {
    return ownedPaths;
  }
  const todos = parseStringList(value.todos, `${path}.todos`, "Todo strings");
  if (!todos.ok) {
    return todos;
  }

  const maxRetries = parseMaxRetries(value.maxRetries, `${path}.maxRetries`);
  if (!maxRetries.ok) {
    return maxRetries;
  }

  const outputSchemaJson = parseNullableString(
    value.outputSchemaJson,
    `${path}.outputSchemaJson`,
  );
  if (!outputSchemaJson.ok) {
    return outputSchemaJson;
  }
  const harnessId = parseNullableString(value.harnessId, `${path}.harnessId`);
  if (!harnessId.ok) {
    return harnessId;
  }

  return {
    ok: true,
    value: {
      description,
      key,
      title,
      ...(harnessId.value === undefined ? {} : { harnessId: harnessId.value }),
      ...(maxRetries.value === undefined ? {} : { maxRetries: maxRetries.value }),
      ...(outputSchemaJson.value === undefined
        ? {}
        : { outputSchemaJson: outputSchemaJson.value }),
      ...(ownedPaths.value === undefined ? {} : { ownedPaths: ownedPaths.value }),
      ...(role === undefined ? {} : { role }),
      ...(todos.value === undefined ? {} : { todos: todos.value }),
    },
  };
};

const parseTaskSpecs = (
  value: unknown,
  path: string,
): ParseResult<readonly TaskSpecInput[] | undefined> => {
  if (value === undefined) {
    return { ok: true, value: undefined };
  }
  if (!Array.isArray(value)) {
    return { message: `${path} must be an array of task objects`, ok: false };
  }
  const tasks: TaskSpecInput[] = [];
  for (const [index, entry] of value.entries()) {
    const parsed = parseTaskSpec(entry, `${path}[${index}]`);
    if (!parsed.ok) {
      return parsed;
    }
    tasks.push(parsed.value);
  }
  return { ok: true, value: tasks };
};

const parseTaskEdges = (
  value: unknown,
  path: string,
): ParseResult<readonly TaskEdgeInput[] | undefined> => {
  if (value === undefined) {
    return { ok: true, value: undefined };
  }
  if (!Array.isArray(value)) {
    return { message: `${path} must be an array of edge objects`, ok: false };
  }
  const edges: TaskEdgeInput[] = [];
  for (const [index, entry] of value.entries()) {
    const edgePath = `${path}[${index}]`;
    if (!isRecord(entry)) {
      return { message: `${edgePath} must be an object`, ok: false };
    }
    const fromKey = optionalString(entry.fromKey);
    if (fromKey === undefined) {
      return { message: `${edgePath}.fromKey must be a non-empty string`, ok: false };
    }
    const toKey = optionalString(entry.toKey);
    if (toKey === undefined) {
      return { message: `${edgePath}.toKey must be a non-empty string`, ok: false };
    }
    const { kind } = entry;
    if (kind !== undefined && !isTaskEdgeKind(kind)) {
      return { message: `${edgePath}.kind must be "depends_on" | "contract_data"`, ok: false };
    }
    edges.push({ fromKey, toKey, ...(kind === undefined ? {} : { kind }) });
  }
  return { ok: true, value: edges };
};

const parseOutputJson = (  value: unknown,
  path: string,
): ParseResult<Record<string, unknown> | undefined> => {
  if (value === undefined) {
    return { ok: true, value: undefined };
  }
  if (!isRecord(value)) {
    return { message: `${path} must be a JSON object`, ok: false };
  }
  return { ok: true, value };
};

const callTool = (input: {
  readonly id: JsonRpcId;
  readonly kind: McpWorkspaceKind;
  readonly workspaceId: string;
  readonly executor: MissionToolExecutor;
  readonly name: string;
  readonly args: Record<string, unknown>;
}): Effect.Effect<McpReply> => {
  const tool = findTool(input.kind, input.name);
  if (tool === undefined) {
    // Role isolation is a hard boundary: a Plan session naming a Mission tool
    // is a protocol error, not a silent no-op.
    return Effect.succeed(
      toolError(input.id, `tool ${input.name} is not available to a ${input.kind} workspace`),
    );
  }

  switch (tool.name) {
    case "explore": {
      const task = optionalString(input.args.task);
      if (task === undefined) {
        return Effect.succeed(
          toolError(input.id, "explore requires a non-empty task")
        );
      }
      if (input.executor.explore === undefined) {
        return Effect.succeed(
          toolError(input.id, "explore subagent is not configured")
        );
      }
      const cwd = optionalString(input.args.cwd);
      return Effect.map(
        input.executor.explore(input.workspaceId, {
          task,
          ...(cwd === undefined ? {} : { cwd }),
        }),
        (result) => toolResult(input.id, result)
      ).pipe(Effect.catch((error) => Effect.succeed(toolError(input.id, error.message))));
    }
    case "create_mission": {
      const name = optionalString(input.args.name);
      const goal = optionalString(input.args.goal);
      if (name === undefined || goal === undefined) {
        return Effect.succeed(
          toolError(input.id, "create_mission requires non-empty name and goal"),
        );
      }
      const rawWorkflow = input.args.workflow;
      if (rawWorkflow !== undefined && rawWorkflow !== "full" && rawWorkflow !== "hotfix") {
        return Effect.succeed(
          toolError(input.id, 'create_mission workflow must be "full" or "hotfix"'),
        );
      }
      return Effect.map(
        input.executor.createMission(input.workspaceId, {
          goal,
          ...(optionalString(input.args.harnessId) === undefined
            ? {}
            : { harnessId: optionalString(input.args.harnessId) }),
          name,
          ...(rawWorkflow === undefined ? {} : { workflow: rawWorkflow }),
        }),
        (result) => toolResult(input.id, result),
      ).pipe(Effect.catch((error) => Effect.succeed(toolError(input.id, error.message))));
    }
    case "list_missions": {
      return Effect.map(input.executor.listMissions(input.workspaceId), (missions) =>
        toolResult(input.id, { missions }),
      ).pipe(Effect.catch((error) => Effect.succeed(toolError(input.id, error.message))));
    }
    case "orchestration_status": {
      return Effect.map(
        input.executor.orchestrationStatus(input.workspaceId),
        (report) => toolResult(input.id, report),
      ).pipe(Effect.catch((error) => Effect.succeed(toolError(input.id, error.message))));
    }
    case "get_mission": {
      const missionId = optionalString(input.args.missionId);
      if (missionId === undefined) {
        return Effect.succeed(toolError(input.id, "get_mission requires missionId"));
      }
      return Effect.flatMap(input.executor.getMission(input.workspaceId, missionId), (mission) =>
        Effect.succeed(
          mission === null
            ? toolError(input.id, `unknown mission: ${missionId}`)
            : toolResult(input.id, { mission }),
        ),
      ).pipe(Effect.catch((error) => Effect.succeed(toolError(input.id, error.message))));
    }
    case "transition_mission": {
      const { to } = input.args;
      if (to !== "build" && to !== "verify" && to !== "done") {
        return Effect.succeed(
          toolError(input.id, 'transition_mission requires to: "build" | "verify" | "done"'),
        );
      }
      const rawWorkflow = input.args.workflow;
      if (rawWorkflow !== undefined && rawWorkflow !== "full" && rawWorkflow !== "hotfix") {
        return Effect.succeed(
          toolError(input.id, 'transition_mission workflow must be "full" or "hotfix"'),
        );
      }
      const specSummary = optionalString(input.args.specSummary);
      const branchName = optionalString(input.args.branchName);
      const summary = optionalString(input.args.summary);
      const tasks = parseTaskSpecs(input.args.tasks, "transition_mission.tasks");
      if (!tasks.ok) {
        return Effect.succeed(invalidParams(input.id, tasks.message));
      }
      const edges = parseTaskEdges(input.args.edges, "transition_mission.edges");
      if (!edges.ok) {
        return Effect.succeed(invalidParams(input.id, edges.message));
      }
      return Effect.map(
        input.executor.transitionMission(input.workspaceId, {
          ...(branchName === undefined ? {} : { branchName }),
          ...(edges.value === undefined ? {} : { edges: edges.value }),
          ...(specSummary === undefined ? {} : { specSummary }),
          ...(summary === undefined ? {} : { summary }),
          ...(tasks.value === undefined ? {} : { tasks: tasks.value }),
          to,
          ...(rawWorkflow === undefined ? {} : { workflow: rawWorkflow }),
        }),
        (result) => toolResult(input.id, result),
      ).pipe(Effect.catch((error) => Effect.succeed(toolError(input.id, error.message))));
    }
    case "launch_workers": {
      const contractSummary = optionalString(input.args.contractSummary);
      if (contractSummary === undefined) {
        return Effect.succeed(invalidParams(input.id, "launch_workers requires contractSummary"));
      }
      const contractFiles = parseOwnedPaths(
        input.args.contractFiles,
        "launch_workers.contractFiles",
      );
      if (!contractFiles.ok) {
        return Effect.succeed(invalidParams(input.id, contractFiles.message));
      }
      const tasks = parseTaskSpecs(input.args.tasks, "launch_workers.tasks");
      if (!tasks.ok) {
        return Effect.succeed(invalidParams(input.id, tasks.message));
      }
      const edges = parseTaskEdges(input.args.edges, "launch_workers.edges");
      if (!edges.ok) {
        return Effect.succeed(invalidParams(input.id, edges.message));
      }
      return Effect.map(
        input.executor.launchWorkers(input.workspaceId, {
          contractSummary,
          ...(contractFiles.value === undefined ? {} : { contractFiles: contractFiles.value }),
          ...(edges.value === undefined ? {} : { edges: edges.value }),
          ...(tasks.value === undefined ? {} : { tasks: tasks.value }),
        }),
        (result) => toolResult(input.id, result),
      ).pipe(Effect.catch((error) => Effect.succeed(toolError(input.id, error.message))));
    }
    case "message_worker": {
      const taskId = optionalString(input.args.taskId);
      if (taskId === undefined) {
        return Effect.succeed(invalidParams(input.id, "message_worker requires taskId"));
      }
      const message = optionalString(input.args.message);
      if (message === undefined) {
        return Effect.succeed(invalidParams(input.id, "message_worker requires message"));
      }
      const { mode } = input.args;
      if (mode !== undefined && mode !== "reply" && mode !== "steer") {
        return Effect.succeed(
          invalidParams(input.id, 'message_worker mode must be "reply" or "steer"'),
        );
      }
      return Effect.map(
        input.executor.messageWorker(input.workspaceId, {
          message,
          taskId,
          workspaceId: input.workspaceId,
          ...(mode === undefined ? {} : { mode }),
        }),
        (result) => toolResult(input.id, result),
      ).pipe(Effect.catch((error) => Effect.succeed(toolError(input.id, error.message))));
    }
    case "manage_task": {
      const taskId = optionalString(input.args.taskId);
      if (taskId === undefined) {
        return Effect.succeed(invalidParams(input.id, "manage_task requires taskId"));
      }
      const { action } = input.args;
      if (action !== "cancel" && action !== "retry" && action !== "split") {
        return Effect.succeed(
          invalidParams(input.id, 'manage_task requires action: "cancel" | "retry" | "split"'),
        );
      }
      const reason = optionalString(input.args.reason);
      const subtasks = parseTaskSpecs(input.args.subtasks, "manage_task.subtasks");
      if (!subtasks.ok) {
        return Effect.succeed(invalidParams(input.id, subtasks.message));
      }
      if (action === "split" && (subtasks.value === undefined || subtasks.value.length === 0)) {
        return Effect.succeed(
          invalidParams(input.id, 'manage_task action "split" requires subtasks'),
        );
      }
      return Effect.map(
        input.executor.manageTask(input.workspaceId, {
          action,
          taskId,
          workspaceId: input.workspaceId,
          ...(reason === undefined ? {} : { reason }),
          ...(subtasks.value === undefined ? {} : { subtasks: subtasks.value }),
        }),
        (result) => toolResult(input.id, result),
      ).pipe(Effect.catch((error) => Effect.succeed(toolError(input.id, error.message))));
    }
    case "message_leader": {
      const { kind } = input.args;
      if (kind !== "question" && kind !== "stuck" && kind !== "progress") {
        return Effect.succeed(
          invalidParams(
            input.id,
            'message_leader requires kind: "question" | "stuck" | "progress"',
          ),
        );
      }
      const message = optionalString(input.args.message);
      if (message === undefined) {
        return Effect.succeed(invalidParams(input.id, "message_leader requires message"));
      }
      return Effect.map(
        input.executor.messageLeader(input.workspaceId, {
          kind,
          message,
          workspaceId: input.workspaceId,
        }),
        (result) => toolResult(input.id, result),
      ).pipe(Effect.catch((error) => Effect.succeed(toolError(input.id, error.message))));
    }
    case "complete_task": {
      const summary = optionalString(input.args.summary);
      if (summary === undefined) {
        return Effect.succeed(invalidParams(input.id, "complete_task requires summary"));
      }
      const outputJson = parseOutputJson(input.args.outputJson, "complete_task.outputJson");
      if (!outputJson.ok) {
        return Effect.succeed(invalidParams(input.id, outputJson.message));
      }
      return Effect.map(
        input.executor.completeTask(input.workspaceId, {
          summary,
          workspaceId: input.workspaceId,
          ...(outputJson.value === undefined ? {} : { outputJson: outputJson.value }),
        }),
        (result) => toolResult(input.id, result),
      ).pipe(Effect.catch((error) => Effect.succeed(toolError(input.id, error.message))));
    }
    case "update_todos": {
      const todos = parseTodoItems(input.args.todos, "update_todos.todos");
      if (!todos.ok) {
        return Effect.succeed(invalidParams(input.id, todos.message));
      }
      if (todos.value === undefined) {
        return Effect.succeed(invalidParams(input.id, "update_todos requires todos"));
      }
      return Effect.map(
        input.executor.updateTodos(input.workspaceId, {
          todos: todos.value,
          workspaceId: input.workspaceId,
        }),
        (result) => toolResult(input.id, result),
      ).pipe(Effect.catch((error) => Effect.succeed(toolError(input.id, error.message))));
    }
    default: {
      return Effect.succeed(toolError(input.id, `unimplemented tool: ${input.name}`));
    }
  }
};

/**
 * Handles one JSON-RPC frame from a harness's `/mcp` client. Returns the
 * reply the HTTP layer should serialize (`accepted` → `202`).
 */
export const handleMcpMessage = (input: {
  readonly message: unknown;
  readonly kind: McpWorkspaceKind;
  readonly workspaceId: string;
  readonly executor: MissionToolExecutor;
}): Effect.Effect<McpReply> => {
  if (typeof input.message !== "object" || input.message === null) {
    return Effect.succeed({
      code: JSON_RPC_PARSE_ERROR,
      id: null,
      kind: "error",
      message: "invalid JSON-RPC frame",
    });
  }
  const frame = input.message as JsonRpcRequest;
  const id = frame.id ?? null;
  const method = typeof frame.method === "string" ? frame.method : undefined;
  if (method === undefined) {
    return Effect.succeed({
      code: JSON_RPC_INVALID_PARAMS,
      id,
      kind: "error",
      message: "missing method",
    });
  }

  const params = asRecord(frame.params);
  switch (method) {
    case "initialize": {
      return Effect.succeed({
        id,
        kind: "result",
        result: {
          capabilities: { tools: { listChanged: false } },
          protocolVersion: MCP_PROTOCOL_VERSION,
          serverInfo: { name: "sakti", version: "0.1.0" },
        },
      });
    }
    case "notifications/initialized":
    case "notifications/cancelled": {
      return Effect.succeed({ kind: "accepted" });
    }
    case "ping": {
      return Effect.succeed({ id, kind: "result", result: {} });
    }
    case "tools/list": {
      return Effect.succeed({
        id,
        kind: "result",
        result: { tools: toolsForKind(input.kind) },
      });
    }
    case "tools/call": {
      const name = optionalString(params.name);
      if (name === undefined) {
        return Effect.succeed({
          code: JSON_RPC_INVALID_PARAMS,
          id,
          kind: "error",
          message: "tools/call requires a tool name",
        });
      }
      return callTool({
        args: asRecord(params.arguments),
        executor: input.executor,
        id,
        kind: input.kind,
        name,
        workspaceId: input.workspaceId,
      });
    }
    default: {
      return Effect.succeed({
        code: JSON_RPC_METHOD_NOT_FOUND,
        id,
        kind: "error",
        message: `Method not found: ${method}`,
      });
    }
  }
};

/** Serializes a reply as an HTTP status + JSON body (202 has no body). */
export const toMcpHttpResponse = (
  reply: McpReply,
): { readonly status: number; readonly body: unknown } => {
  switch (reply.kind) {
    case "accepted": {
      return { body: undefined, status: 202 };
    }
    case "result": {
      return {
        body: { id: reply.id, jsonrpc: "2.0", result: reply.result },
        status: 200,
      };
    }
    case "error": {
      return {
        body: {
          error: { code: reply.code, message: reply.message },
          id: reply.id,
          jsonrpc: "2.0",
        },
        status: 200,
      };
    }
  }
};

/** Exported for the transport's own argument validation tests. */
export const validateToolCall = (
  kind: McpWorkspaceKind,
  name: string,
): ReturnType<typeof findTool> => findTool(kind, name);

export const invalidInput = (message: string) => missionError("invalid_input", message);
