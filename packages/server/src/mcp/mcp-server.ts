import { Effect } from "effect";

import { missionError } from "../mission/mission-service.ts";
import type { McpWorkspaceKind, MissionToolExecutor } from "../mission/mission-service.ts";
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
      if (to !== "build" && to !== "review" && to !== "done") {
        return Effect.succeed(
          toolError(input.id, 'transition_mission requires to: "build" | "review" | "done"'),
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
      return Effect.map(
        input.executor.transitionMission(input.workspaceId, {
          ...(branchName === undefined ? {} : { branchName }),
          ...(specSummary === undefined ? {} : { specSummary }),
          ...(summary === undefined ? {} : { summary }),
          to,
          ...(rawWorkflow === undefined ? {} : { workflow: rawWorkflow }),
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
