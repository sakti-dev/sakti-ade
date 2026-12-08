import { Effect, Stream } from "effect";
import type { Schema } from "effect";
import { McpSchema } from "effect/ai";
import type { Tool, Toolkit } from "effect/ai";

import { MissionError } from "../../../mission/mission-service.ts";
import type { McpToolExposureMode, McpWorkspaceKind } from "../../mcp-invocation-context.ts";
import { reads } from "../../mcp-tool-access.ts";
import type { Declaration } from "../../mcp-tool-access.ts";
import { CORE_TOOLS } from "../../mcp-tool-exposure.ts";
import type { McpToolExposure } from "../../mcp-tool-exposure.ts";
import { TOOL_CALL, TOOL_SEARCH, ToolCallError } from "./tools.ts";
import type { ToolSearchToolHandlers } from "./tools.ts";

/**
 * Handlers for the discovery toolkit.
 *
 * `tool_search` asks `McpToolExposure` what may be discovered, and `tool_call`
 * forwards to a tool that is already registered with the guarded handler layer,
 * so proxying can never bypass an `McpToolAccess` declaration.
 */

/** Everything a proxied call can legitimately fail with. */
export type ToolInvocationError = MissionError | McpSchema.McpError | ToolCallError;

/** Per-request scope the discovery tools resolve lazily, once per call. */
export interface ToolSearchRequestContext {
  /** Role whose tool surface may be discovered and invoked. */
  readonly kind: Effect.Effect<McpWorkspaceKind>;
  /** Exposure mode negotiated for the request. */
  readonly mode: Effect.Effect<McpToolExposureMode>;
  /** `/mcp` session id used to track unlocked tools. */
  readonly sessionId: Effect.Effect<string>;
}

/**
 * Runs one registered tool by name.
 *
 * The error channel is deliberately open: the caller decides how a delegated
 * failure is surfaced, because the same invoker serves every toolkit.
 */
export interface ToolCallInvoker {
  readonly invoke: (name: string, params: Schema.Json) => Effect.Effect<unknown, unknown>;
}

/** Wraps anything that is not already a protocol or Mission failure. */
export const toInvocationError = (error: unknown): ToolInvocationError => {
  if (error instanceof MissionError || error instanceof McpSchema.McpErrorBase) {
    return error;
  }
  const message =
    typeof error === "object" && error !== null && "message" in error
      ? String((error as { readonly message: unknown }).message)
      : String(error);
  return new ToolCallError({ message });
};

/**
 * Adapts an in-process toolkit to `tool_call`.
 *
 * `toolkit` must be a resolved `Toolkit` whose handlers were built with
 * `McpToolAccess.toToolkitLayer`; `handle` then runs the target tool's
 * declaration prelude before the handler, which is what keeps a proxied call as
 * restricted as a direct one.
 */
export const makeToolkitInvoker = <Tools extends Record<string, Tool.Any>>(
  toolkit: Toolkit.WithHandler<Tools>,
): ToolCallInvoker => ({
  invoke: (name, params) => {
    const program = Effect.gen(function* invokeTool() {
      if (!Object.hasOwn(toolkit.tools, name)) {
        return yield* Effect.fail(new ToolCallError({ message: `unknown tool: ${name}` }));
      }
      const stream = yield* toolkit.handle(name as keyof Tools, params);
      const [first] = yield* Stream.runCollect(stream);
      if (first === undefined) {
        return yield* Effect.fail(new ToolCallError({ message: `${name} produced no result` }));
      }
      if (first.isFailure) {
        return yield* Effect.fail(first.result);
      }
      return first.result;
    });
    // The instance already carries its handler layer, and
    // `Tool.HandlerServices` cannot reduce over a generic `Tools`, so the
    // residual requirement is erased rather than threaded through every caller.
    return program as unknown as Effect.Effect<unknown, unknown>;
  },
});

/** Construction options for the discovery handlers. */
export interface ToolSearchHandlerOptions {
  /** Shared exposure state: session unlocks and the notifier. */
  readonly exposure: McpToolExposure;
  /** Delegation target for `tool_call`. */
  readonly invoke: ToolCallInvoker["invoke"];
  /** Per-request scope. */
  readonly request: ToolSearchRequestContext;
}

/**
 * Builds the discovery handlers for one request.
 *
 * `tool_call` refuses unknown tools, the discovery tools themselves, and tools
 * outside the caller's role before delegating; the delegated tool's own
 * declaration then runs on top of that.
 */
export const makeToolSearchHandlers = ({
  exposure,
  invoke,
  request,
}: ToolSearchHandlerOptions): ToolSearchToolHandlers => ({
  tool_call: (input) =>
    Effect.gen(function* callTool() {
      const kind = yield* request.kind;
      const target = input.name;
      if (target === TOOL_SEARCH || target === TOOL_CALL) {
        return yield* Effect.fail(
          new ToolCallError({
            message: `${target} cannot be invoked through tool_call`,
          }),
        );
      }
      if (!CORE_TOOLS[kind].includes(target)) {
        return yield* Effect.fail(
          new ToolCallError({
            message: `tool ${target} is not available to a ${kind} workspace`,
          }),
        );
      }
      // `arguments` was decoded from JSON, so it is a JSON value already.
      return yield* invoke(target, input.arguments as unknown as Schema.Json);
    }).pipe(Effect.mapError(toInvocationError)),
  tool_search: (input) =>
    Effect.gen(function* searchTools() {
      const kind = yield* request.kind;
      const mode = yield* request.mode;
      const sessionId = yield* request.sessionId;
      return yield* exposure.search(sessionId, input.query, {
        allowedTools: CORE_TOOLS[kind],
        mode,
      });
    }),
});

/**
 * Access declarations for the discovery tools.
 *
 * Every role may discover tools; the delegated tool enforces its own role, so a
 * plan session that proxies a mission tool is rejected there rather than here.
 */
export const toolSearchDeclarations = {
  tool_call: reads(["mission", "plan", "worker"]),
  tool_search: reads(["mission", "plan", "worker"]),
} as const satisfies Record<keyof ToolSearchToolHandlers, Declaration>;
