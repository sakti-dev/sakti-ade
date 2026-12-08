import { Effect, Layer, Result, Stream } from "effect";
import type { Context, Scope } from "effect";
import { McpProtocol, McpSchema, McpServer } from "effect/ai";
import { HttpRouter, HttpServerRequest, HttpServerResponse } from "effect/http";

import type { HistoryStore } from "../history/history-store.ts";
import { mcpWorkspaceKindFor } from "../mission/mission-service.ts";
import type { MissionToolExecutor } from "../mission/mission-service.ts";
import { McpInvocationContext } from "./mcp-invocation-context.ts";
import type {
  McpToolExposureMode,
  McpWorkspaceKind,
} from "./mcp-invocation-context.ts";
import {
  reads,
  toToolkitLayer,
  writesMission,
  writesPlan,
  writesWorker,
} from "./mcp-tool-access.ts";
import { handleMcpMessage, toMcpHttpResponse } from "./mcp-server.ts";
import { makeMissionHandlers } from "./toolkits/mission/handlers.ts";
import { MissionToolkit } from "./toolkits/mission/tools.ts";
import { makePlanHandlers } from "./toolkits/plan/handlers.ts";
import { PlanToolkit } from "./toolkits/plan/tools.ts";
import { makeWorkerHandlers } from "./toolkits/worker/handlers.ts";
import { WorkerToolkit } from "./toolkits/worker/tools.ts";

/**
 * Streamable HTTP `/mcp` endpoint, built on `effect/ai`'s `McpServer`.
 *
 * One module owns everything `/mcp`: the per-request scope middleware that
 * turns `x-sakti-token` / `Authorization: Bearer` plus `x-sakti-workspace-id`
 * into an `McpInvocationContext`, the per-role `McpServer.visibility` filters
 * that keep a Plan session from even seeing Mission tools, and the
 * `McpServer.layerHttp` mount that advertises the resulting `tools/list`.
 *
 * Two client shapes reach this endpoint:
 *
 * - **Streamable HTTP** clients (`Accept: … text/event-stream`, session
 *   negotiation, `Mcp-Session-Id`, `DELETE` termination) go through
 *   `McpServer.layerHttp`. Its protocol layer owns `initialize`,
 *   `notifications/*`, and per-session tool state.
 * - **Stateless JSON-RPC** clients that POST `application/json` and read a
 *   single JSON body keep the pre-`layerHttp` framing (`handleMcpMessage`).
 *   Bundled ACP harnesses and the Mission e2e suite speak only this, so the
 *   fallback keeps them on the wire format they were built against instead of
 *   forcing every harness through session negotiation.
 *
 * Both paths share one authentication/scope resolver (`scopeMcpRequest`) and
 * one role-enforcing handler set, so a stateless call cannot bypass
 * `McpToolAccess`.
 */

/** Path of the Streamable HTTP endpoint. */
export const MCP_PATH = "/mcp";

/** Bearer token header (the `Authorization` header is accepted as well). */
export const MCP_TOKEN_HEADER = "x-sakti-token";
/** Workspace the call is scoped to; resolves its role (`plan`/`mission`/`worker`). */
export const MCP_WORKSPACE_HEADER = "x-sakti-workspace-id";
/** Optional exposure strategy; defaults to `full` until Slice 3 lands. */
export const MCP_TOOL_EXPOSURE_HEADER = "x-sakti-tool-exposure";

export const MCP_SERVER_NAME = "sakti";
export const MCP_SERVER_VERSION = "0.1.0";

/** JSON-RPC `-32001`: token mismatch. */
export const MCP_UNAUTHORIZED_CODE = -32_001;
/** JSON-RPC `-32002`: missing or unknown workspace scope. */
export const MCP_WORKSPACE_REQUIRED_CODE = -32_002;
/** JSON-RPC `-32603`: transport-level failure inside the MCP layer. */
export const MCP_INTERNAL_ERROR_CODE = -32_603;

/**
 * Protocol revisions served by the endpoint. `2025-06-18` is the revision the
 * bundled harnesses negotiate; newer clients downgrade through `initialize`.
 */
export const MCP_PROTOCOLS = [McpProtocol.v2025_06_18] as const;

const CORS_ORIGIN_HEADER = "Access-Control-Allow-Origin";
const CORS_EXPOSE_HEADERS = "Mcp-Session-Id, Mcp-Protocol-Version";
const SSE_KEEPALIVE = "20 seconds";

type HistoryStoreShape = Context.Service.Shape<typeof HistoryStore>;

/** Everything `/mcp` needs from the runtime; all of it is resolved once. */
export interface SaktiMcpOptions {
  readonly token: string;
  readonly historyStore: HistoryStoreShape;
  readonly missionTools: MissionToolExecutor;
  /** Mount path; defaults to {@link MCP_PATH}. */
  readonly path?: HttpRouter.PathInput | undefined;
}

/** Identity a validated `/mcp` request carries into the toolkits. */
export interface McpRequestScope {
  readonly workspaceId: string;
  readonly kind: McpWorkspaceKind;
  readonly exposureMode: McpToolExposureMode;
}

/** Why a `/mcp` request could not be scoped to a workspace. */
export type McpScopeRejection =
  | { readonly _tag: "Unauthorized"; readonly message: string }
  | { readonly _tag: "MissingWorkspace"; readonly message: string }
  | { readonly _tag: "UnsupportedWorkspaceKind"; readonly message: string };

/** Narrows an exposure header value, defaulting to `full`. */
export const parseExposureMode = (
  value: string | undefined
): McpToolExposureMode => {
  const normalized = value?.trim().toLowerCase();
  switch (normalized) {
    case "deferred":
    case "deferred-proxy":
    case "full": {
      return normalized;
    }
    default: {
      return "full";
    }
  }
};

/** `Authorization: Bearer <token>` → `<token>`. */
const bearerToken = (authorization: string | undefined): string | undefined => {
  if (authorization === undefined) {
    return undefined;
  }
  const [scheme, ...rest] = authorization.trim().split(/\s+/u);
  if (scheme?.toLowerCase() !== "bearer" || rest.length === 0) {
    return undefined;
  }
  const token = rest.join(" ");
  return token.length === 0 ? undefined : token;
};

/** True when the request carries the Sakti token on either accepted header. */
export const hasMcpToken = (
  headers: Readonly<Record<string, string | undefined>>,
  token: string
): boolean =>
  headers[MCP_TOKEN_HEADER] === token ||
  bearerToken(headers.authorization) === token;

/**
 * Resolves the workspace a `/mcp` request is scoped to.
 *
 * The token gate and the workspace lookup are the same code path for every
 * transport, so the stateless fallback and `McpServer.layerHttp` cannot drift
 * apart on who is allowed to see which tool surface.
 */
export const scopeMcpRequest = (input: {
  readonly headers: Readonly<Record<string, string | undefined>>;
  readonly historyStore: HistoryStoreShape;
  readonly token: string;
}): Effect.Effect<McpRequestScope, McpScopeRejection> =>
  Effect.gen(function* scopeRequest() {
    if (!hasMcpToken(input.headers, input.token)) {
      return yield* Effect.fail<McpScopeRejection>({
        _tag: "Unauthorized",
        message: "unauthorized",
      });
    }
    const workspaceId = input.headers[MCP_WORKSPACE_HEADER] ?? "";
    if (workspaceId.trim().length === 0) {
      return yield* Effect.fail<McpScopeRejection>({
        _tag: "MissingWorkspace",
        message: "missing or unknown x-sakti-workspace-id header",
      });
    }
    const location = yield* input.historyStore
      .getWorkspaceLocation(workspaceId)
      .pipe(Effect.catch(() => Effect.succeed(null)));
    if (location === null) {
      return yield* Effect.fail<McpScopeRejection>({
        _tag: "MissingWorkspace",
        message: "missing or unknown x-sakti-workspace-id header",
      });
    }
    const kind = mcpWorkspaceKindFor(location.kind);
    if (kind === null) {
      return yield* Effect.fail<McpScopeRejection>({
        _tag: "UnsupportedWorkspaceKind",
        message: `workspace kind ${location.kind} has no MCP tool surface`,
      });
    }
    return {
      exposureMode: parseExposureMode(input.headers[MCP_TOOL_EXPOSURE_HEADER]),
      kind,
      workspaceId,
    };
  });

/** JSON-RPC code each rejection maps to. */
const SCOPE_REJECTION_CODES: Record<McpScopeRejection["_tag"], number> = {
  MissingWorkspace: MCP_WORKSPACE_REQUIRED_CODE,
  Unauthorized: MCP_UNAUTHORIZED_CODE,
  UnsupportedWorkspaceKind: MCP_WORKSPACE_REQUIRED_CODE,
};

/** HTTP status the same rejection becomes on the wire. */
const SCOPE_REJECTION_STATUSES: Record<McpScopeRejection["_tag"], number> = {
  MissingWorkspace: 400,
  Unauthorized: 401,
  UnsupportedWorkspaceKind: 403,
};

/** Maps a scope rejection to the JSON-RPC error the transport returns. */
const scopeRejectionError = (
  rejection: McpScopeRejection
): McpSchema.McpError =>
  new McpSchema.McpErrorBase({
    code: SCOPE_REJECTION_CODES[rejection._tag],
    message: rejection.message,
  });

const scopeRejectionStatus = (rejection: McpScopeRejection): number =>
  SCOPE_REJECTION_STATUSES[rejection._tag];

const withCors = (
  response: HttpServerResponse.HttpServerResponse
): HttpServerResponse.HttpServerResponse =>
  response.pipe(
    HttpServerResponse.setHeader(CORS_ORIGIN_HEADER, "*"),
    HttpServerResponse.setHeader("Access-Control-Expose-Headers", CORS_EXPOSE_HEADERS)
  );

const jsonRpcRejection = (
  status: number,
  code: number,
  message: string
): HttpServerResponse.HttpServerResponse =>
  withCors(
    HttpServerResponse.jsonUnsafe(
      { error: { code, message }, id: null, jsonrpc: "2.0" },
      { status }
    )
  );

const describeError = (error: unknown): string =>
  error instanceof Error ? error.message : "internal error";

/**
 * Runs the `McpServer.layerHttp` handler for the current request.
 *
 * The handler reads the request from context, so it is supplied explicitly;
 * a transport defect becomes a `-32603` response instead of a dropped
 * connection, and interruption (client abort) is left untouched.
 */
const runStreamable = (
  handler: McpStreamableHandler,
  request: HttpServerRequest.HttpServerRequest
): Effect.Effect<HttpServerResponse.HttpServerResponse, never, Scope.Scope> =>
  Effect.provideService(handler, HttpServerRequest.HttpServerRequest, request).pipe(
    Effect.catch((error: unknown) =>
      Effect.succeed(
        jsonRpcRejection(500, MCP_INTERNAL_ERROR_CODE, describeError(error))
      )
    ),
    Effect.catchDefect(() =>
      Effect.succeed(
        jsonRpcRejection(
          500,
          MCP_INTERNAL_ERROR_CODE,
          "internal MCP transport failure"
        )
      )
    ),
    Effect.map(withCors)
  );

/** `405` with the methods this endpoint actually serves. */
const methodNotAllowed = (
  allow: string
): HttpServerResponse.HttpServerResponse =>
  withCors(
    HttpServerResponse.text("method not allowed", {
      headers: { allow },
      status: 405,
    })
  );

/**
 * `GET /mcp`: an idle server-to-client SSE channel.
 *
 * `McpServer.layerHttp` publishes notifications on the POST that caused them
 * and answers `GET` with `405`, so this stream carries only keep-alive
 * comments. Clients that open it (the revision allows a server to offer it)
 * get a live channel instead of a method error, which is where Slice 3's
 * `notifications/tools/list_changed` will land.
 */
const openSseStream = (): HttpServerResponse.HttpServerResponse => {
  const encoder = new TextEncoder();
  const body = Stream.concat(
    Stream.make(encoder.encode(": sakti /mcp stream open\n\n")),
    Stream.tick(SSE_KEEPALIVE).pipe(
      Stream.map(() => encoder.encode(": ping\n\n"))
    )
  );
  return HttpServerResponse.stream(body, {
    contentType: "text/event-stream",
    headers: { "cache-control": "no-cache", connection: "keep-alive" },
  });
};

/** A `McpServer.layerHttp` handler, ready to serve one request. */
export type McpStreamableHandler = Effect.Effect<
  HttpServerResponse.HttpServerResponse,
  never,
  HttpServerRequest.HttpServerRequest | Scope.Scope
>;

/** True when the client negotiated the server-to-client SSE stream. */
export const acceptsEventStream = (accept: string | undefined): boolean =>
  (accept ?? "").toLowerCase().includes("text/event-stream");

const PLAN_DECLARATIONS = {
  create_mission: writesPlan(),
  get_mission: reads(["plan"]),
  list_missions: reads(["plan"]),
} as const;

const MISSION_DECLARATIONS = {
  manage_task: writesMission(),
  message_worker: writesMission(),
  transition_mission: writesMission(),
} as const;

const WORKER_DECLARATIONS = {
  complete_task: writesWorker(),
  message_leader: writesWorker(),
} as const;

/**
 * Hides a toolkit from roles that may not call it, so `tools/list` never
 * advertises a tool the `McpToolAccess` prelude would reject.
 */
const visibleTo = (allowed: readonly McpWorkspaceKind[]) =>
  McpServer.visibility(() =>
    McpInvocationContext.pipe(
      Effect.map((scope) => allowed.includes(scope.kind))
    )
  );

/**
 * Registers `PlanToolkit`, `MissionToolkit`, and `WorkerToolkit` behind one
 * request-scope middleware and their per-role visibility filters.
 */
const registrationsLayer = (
  input: SaktiMcpOptions,
  requestScope: ReturnType<typeof scopeMiddleware>
) => {
  /**
   * Handlers read the workspace from the request-scoped context rather than a
   * service requirement in their signature (Slice 1 keeps them requirement
   * free). The access prelude runs first and fails with `-32603` when the
   * context is missing, so this read cannot silently fall through.
   */
  const workspaceId = McpInvocationContext.pipe(
    Effect.map((scope) => scope.workspaceId)
  ) as unknown as Effect.Effect<string>;
  const executor = input.missionTools;
  return Layer.mergeAll(
    McpServer.toolkit(PlanToolkit).pipe(
      Layer.provide(visibleTo(["plan"]).combine(requestScope).layer),
      Layer.provide(
        toToolkitLayer(
          PlanToolkit,
          PLAN_DECLARATIONS,
          makePlanHandlers(executor, workspaceId)
        )
      )
    ),
    McpServer.toolkit(MissionToolkit).pipe(
      Layer.provide(visibleTo(["mission"]).combine(requestScope).layer),
      Layer.provide(
        toToolkitLayer(
          MissionToolkit,
          MISSION_DECLARATIONS,
          makeMissionHandlers(executor, workspaceId)
        )
      )
    ),
    McpServer.toolkit(WorkerToolkit).pipe(
      Layer.provide(visibleTo(["worker"]).combine(requestScope).layer),
      Layer.provide(
        toToolkitLayer(
          WorkerToolkit,
          WORKER_DECLARATIONS,
          makeWorkerHandlers(executor, workspaceId)
        )
      )
    )
  );
};

/**
 * Resolves `McpInvocationContext` once per request for every registration.
 *
 * `McpServer.middleware` never runs for `initialize`, so the transport also
 * rejects unruly frames before they reach here; this layer is the defense for
 * `tools/list` and `tools/call`, which is where role isolation must hold.
 */
const scopeMiddleware = (input: SaktiMcpOptions) =>
  McpServer.middleware<{ provides: McpInvocationContext }>()(
    Effect.succeed((effect, { headers }: McpServer.MiddlewareOptions) =>
      scopeMcpRequest({
        headers,
        historyStore: input.historyStore,
        token: input.token,
      }).pipe(
        Effect.mapError(scopeRejectionError),
        Effect.flatMap((scope) =>
          Effect.provideService(effect, McpInvocationContext, scope)
        )
      )
    )
  );

/**
 * Mounts `/mcp` through `McpServer.layerHttp`.
 *
 * The layer carries no service requirements: the token, the history store used
 * to resolve workspace roles, and the Mission executor are closed over at
 * construction, so the transport can be built (and unit-tested) from a bare
 * `HttpRouter`.
 */
export const layerSaktiMcpHttp = (input: SaktiMcpOptions) => {
  const requestScope = scopeMiddleware(input);
  return McpServer.layerHttp({
    allowSessionTermination: true,
    name: MCP_SERVER_NAME,
    path: input.path ?? MCP_PATH,
    protocols: MCP_PROTOCOLS,
    registrations: registrationsLayer(input, requestScope),
    version: MCP_SERVER_VERSION,
  });
};

/**
 * Builds the `McpServer.layerHttp` request handler once, for the lifetime of
 * the runtime.
 */
export const createMcpHttpHandler = (
  input: SaktiMcpOptions
): Effect.Effect<McpStreamableHandler, never, Scope.Scope> =>
  HttpRouter.toHttpEffect(layerSaktiMcpHttp(input)) as unknown as Effect.Effect<
    McpStreamableHandler,
    never,
    Scope.Scope
  >;

/** Per-request inputs for {@link handleMcpHttpRequest}. */
export interface McpHttpRouteRequest extends SaktiMcpOptions {
  readonly request: HttpServerRequest.HttpServerRequest;
  /** The built `McpServer.layerHttp` handler, when the runtime installed one. */
  readonly streamable: McpStreamableHandler | undefined;
}

/**
 * Serves one `/mcp` request.
 *
 * Owns the HTTP-level policy — CORS, `401` for a bad token, `400` for a missing
 * or unknown workspace, `403` for a workspace kind without an MCP surface,
 * `405` for methods the endpoint does not serve — and then hands the frame to
 * either `McpServer.layerHttp` (Streamable HTTP) or the stateless JSON-RPC
 * fallback.
 */
export const handleMcpHttpRequest = (
  input: McpHttpRouteRequest
): Effect.Effect<
  HttpServerResponse.HttpServerResponse,
  never,
  Scope.Scope
> =>
  Effect.gen(function* handleRoute() {
    const { request } = input;
    if (request.method === "OPTIONS") {
      return withCors(
        HttpServerResponse.empty({
          headers: {
            "Access-Control-Allow-Headers":
              "Authorization, Content-Type, X-Sakti-Token, X-Sakti-Workspace-Id, X-Sakti-Tool-Exposure, Mcp-Session-Id, Mcp-Protocol-Version, Mcp-Name",
            "Access-Control-Allow-Methods":
              "GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS",
          },
          status: 204,
        })
      );
    }

    const scoped = yield* scopeMcpRequest({
      headers: request.headers,
      historyStore: input.historyStore,
      token: input.token,
    }).pipe(Effect.result);
    if (Result.isFailure(scoped)) {
      const rejection = scoped.failure;
      const error = scopeRejectionError(rejection);
      return jsonRpcRejection(
        scopeRejectionStatus(rejection),
        error.code,
        error.message
      );
    }
    const scope = scoped.success;

    switch (request.method) {
      case "GET": {
        return withCors(openSseStream());
      }
      case "DELETE": {
        return input.streamable === undefined
          ? methodNotAllowed("POST")
          : yield* runStreamable(input.streamable, request);
      }
      case "POST": {
        if (
          input.streamable !== undefined &&
          acceptsEventStream(request.headers.accept)
        ) {
          return yield* runStreamable(input.streamable, request);
        }
        const body = yield* request.json.pipe(
          Effect.catch(() => Effect.succeed(undefined))
        );
        const reply = yield* handleMcpMessage({
          executor: input.missionTools,
          kind: scope.kind,
          message: body,
          workspaceId: scope.workspaceId,
        });
        const response = toMcpHttpResponse(reply);
        return withCors(
          response.body === undefined
            ? HttpServerResponse.empty({ status: response.status })
            : HttpServerResponse.jsonUnsafe(response.body, {
                status: response.status,
              })
        );
      }
      default: {
        return methodNotAllowed("GET, POST, DELETE");
      }
    }
  });
