import { Context, Effect, Layer, Option, Queue, Result, Stream } from "effect";
import type { Scope } from "effect";
import { McpProtocol, McpSchema, McpServer, Toolkit } from "effect/ai";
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
import { McpToolExposure } from "./mcp-tool-exposure.ts";
import type { AnnounceListChanged } from "./mcp-tool-exposure.ts";
import { makeExploreHandlers } from "./toolkits/explore/handlers.ts";
import { ExploreToolkit } from "./toolkits/explore/tools.ts";
import { makeMissionHandlers } from "./toolkits/mission/handlers.ts";
import { MissionToolkit } from "./toolkits/mission/tools.ts";
import { makePlanHandlers } from "./toolkits/plan/handlers.ts";
import { PlanToolkit } from "./toolkits/plan/tools.ts";
import {
  makeToolSearchHandlers,
  makeToolkitInvoker,
  toolSearchDeclarations,
} from "./toolkits/tool-search/handlers.ts";
import { ToolSearchToolkit } from "./toolkits/tool-search/tools.ts";
import { makeWorkerHandlers } from "./toolkits/worker/handlers.ts";
import { WorkerToolkit } from "./toolkits/worker/tools.ts";

/**
 * Streamable HTTP `/mcp` endpoint, built on `effect/ai`'s `McpServer`.
 *
 * One module owns everything `/mcp`: the per-request scope middleware that
 * turns `x-sakti-token` / `Authorization: Bearer` plus `x-sakti-workspace-id`
 * into an `McpInvocationContext`, the per-role `McpServer.visibility` filters
 * that keep a Plan session from even seeing Mission tools, the
 * `McpToolExposure` strategy negotiated through `x-sakti-tool-exposure`, and
 * the `McpServer.layerHttp` mount that advertises the resulting `tools/list`.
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
 *   forcing every harness through session negotiation. It always lists the
 *   role's `full` surface: only a negotiated session can defer tools.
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
/** Negotiated exposure strategy; absent means `full`. */
export const MCP_TOOL_EXPOSURE_HEADER = "x-sakti-tool-exposure";
/** Streamable HTTP session id, used to scope SSE announcements. */
export const MCP_SESSION_ID_HEADER = "mcp-session-id";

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

/** JSON-RPC method announced when `tool_search` unlocks new tools. */
const LIST_CHANGED_NOTIFICATION = "notifications/tools/list_changed";

/**
 * Streamable HTTP session the current frame belongs to.
 *
 * `McpToolExposure` keys unlocked tools by session, and only the transport
 * knows the id, so it travels next to `McpInvocationContext`. A stateless
 * `application/json` POST has no session and reports an empty id.
 */
class McpSessionScope extends Context.Service<
  McpSessionScope,
  { readonly sessionId: string }
>()("@sakti/McpSessionScope") {}

/** One `notifications/tools/list_changed` the endpoint announced. */
export interface McpListChangedAnnouncement {
  readonly method: typeof LIST_CHANGED_NOTIFICATION;
  readonly sessionId: string;
}

/**
 * Fan-out of list-changed announcements to the endpoint's open SSE streams.
 *
 * `McpToolExposure` can only announce "something changed", so the transport
 * carries the session id itself and each `GET /mcp` stream filters on it.
 */
export interface McpListChangedBus {
  readonly announce: (sessionId: string) => void;
  readonly subscribe: (
    listener: (announcement: McpListChangedAnnouncement) => void
  ) => () => void;
}

const makeListChangedBus = (): McpListChangedBus => {
  const listeners = new Set<(announcement: McpListChangedAnnouncement) => void>();
  return {
    announce: (sessionId) => {
      const announcement: McpListChangedAnnouncement = {
        method: LIST_CHANGED_NOTIFICATION,
        sessionId,
      };
      for (const listener of listeners) {
        listener(announcement);
      }
    },
    subscribe: (listener) => {
      listeners.add(listener);
      return () => {
        listeners.delete(listener);
      };
    },
  };
};

/**
 * Publishes the MCP-level notification through `McpServer` when the transport
 * exposes the service. It is forked because delivery can wait on a client
 * acknowledgement, and a slow harness must not hold up `tool_search`.
 */
const publishListChanged = (): Effect.Effect<void> =>
  Effect.serviceOption(McpServer.McpServer).pipe(
    Effect.flatMap((server) =>
      Option.isNone(server)
        ? Effect.void
        : Effect.asVoid(
            Effect.forkChild(
              server.value.notifications[LIST_CHANGED_NOTIFICATION]({})
            )
          )
    ),
    Effect.catchDefect(() => Effect.void)
  );

/** Construction options for {@link createMcpToolExposure}. */
export interface SaktiMcpExposureOptions {
  /** Additional announcer run after the transport's own fan-out. */
  readonly announceListChanged?: AnnounceListChanged | undefined;
  /** Reuse an existing bus instead of creating one. */
  readonly bus?: McpListChangedBus | undefined;
  /** Session LRU bound forwarded to `McpToolExposure`. */
  readonly maxSessions?: number | undefined;
}

/**
 * Exposure state of one `/mcp` transport: the shared session LRU plus the bus
 * its SSE streams listen on. Both must be the same instances for the
 * registrations and the route handler, so they are created together.
 */
export interface SaktiMcpToolExposure {
  readonly bus: McpListChangedBus;
  readonly exposure: McpToolExposure;
}

/**
 * Builds the exposure state for one transport.
 *
 * The announcer resolves the session from the fiber the tool handler runs in,
 * then announces on the bus (the harness's `GET /mcp` stream) and on the
 * `McpServer` notification channel.
 */
export const createMcpToolExposure = (
  options: SaktiMcpExposureOptions = {}
): SaktiMcpToolExposure => {
  const bus = options.bus ?? makeListChangedBus();
  const exposure = new McpToolExposure({
    announceListChanged: () =>
      Effect.gen(function* announceListChanged() {
        const session = yield* Effect.serviceOption(McpSessionScope);
        bus.announce(Option.isNone(session) ? "" : session.value.sessionId);
        yield* publishListChanged();
        if (options.announceListChanged !== undefined) {
          yield* options.announceListChanged();
        }
      }),
    ...(options.maxSessions === undefined
      ? {}
      : { maxSessions: options.maxSessions }),
  });
  return { bus, exposure };
};

/** Alias for the `make*`-style construction helpers. */
export const makeMcpToolExposure = createMcpToolExposure;

/**
 * Exposure state each built {@link McpStreamableHandler} owns.
 *
 * The chat server hands the route handler only the handler slot that
 * `createMcpHttpHandler` filled, so the transport keeps the mapping itself
 * rather than widening that slot.
 */
const TRANSPORT_EXPOSURE = new WeakMap<object, SaktiMcpToolExposure>();

let sharedFallbackExposure: SaktiMcpToolExposure | undefined;

/** Exposure state for a transport built outside this module (SSE bus only). */
const fallbackExposure = (): SaktiMcpToolExposure => {
  sharedFallbackExposure ??= createMcpToolExposure();
  return sharedFallbackExposure;
};

type HistoryStoreShape = Context.Service.Shape<typeof HistoryStore>;

/** Everything `/mcp` needs from the runtime; all of it is resolved once. */
export interface SaktiMcpOptions {
  readonly token: string;
  readonly historyStore: HistoryStoreShape;
  readonly missionTools: MissionToolExecutor;
  /** Mount path; defaults to {@link MCP_PATH}. */
  readonly path?: HttpRouter.PathInput | undefined;
  /**
   * Exposure state shared with the route handler. Defaults to a fresh one per
   * transport, so tests and the runtime see the same session LRU either way.
   */
  readonly exposure?: SaktiMcpToolExposure | undefined;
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
 * `GET /mcp`: the server-to-client SSE channel for one session.
 *
 * `McpServer.layerHttp` answers `GET` with `405`, so the endpoint owns this
 * stream: keep-alive comments plus every `notifications/tools/list_changed`
 * the exposure layer announced for the caller's session, which is how a
 * `"deferred"` harness learns that `tools/list` grew after `tool_search`.
 */
const openSseStream = (
  exposure: SaktiMcpToolExposure,
  sessionId: string
): HttpServerResponse.HttpServerResponse => {
  const encoder = new TextEncoder();
  const listChanged = encoder.encode(
    `event: message\ndata: ${JSON.stringify({
      jsonrpc: "2.0",
      method: LIST_CHANGED_NOTIFICATION,
    })}\n\n`
  );
  const announcements = Stream.callback<Uint8Array>((queue) =>
    Effect.acquireRelease(
      Effect.sync(() =>
        exposure.bus.subscribe((announcement) => {
          if (announcement.sessionId === sessionId) {
            Queue.offerUnsafe(queue, listChanged);
          }
        })
      ),
      (unsubscribe) => Effect.sync(unsubscribe)
    )
  );
  const body = Stream.concat(
    Stream.make(encoder.encode(": sakti /mcp stream open\n\n")),
    Stream.merge(
      Stream.tick(SSE_KEEPALIVE).pipe(
        Stream.map(() => encoder.encode(": ping\n\n"))
      ),
      announcements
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
  launch_workers: writesMission(),
  manage_task: writesMission(),
  message_worker: writesMission(),
  orchestration_status: reads(["mission"]),
  transition_mission: writesMission(),
} as const;

const WORKER_DECLARATIONS = {
  complete_task: writesWorker(),
  message_leader: writesWorker(),
  update_todos: writesWorker(),
} as const;

/**
 * Every role toolkit merged into one, used only for `tool_call` delegation:
 * a proxied call resolves its target here so the tools are reachable behind
 * `McpToolAccess` even when `tools/list` never advertised them.
 */
const EXPLORE_DECLARATIONS = {
  explore: reads(["plan", "mission"]),
} as const;

const SaktiDomainToolkit = Toolkit.merge(
  PlanToolkit,
  MissionToolkit,
  WorkerToolkit,
  ExploreToolkit
);

const DOMAIN_DECLARATIONS = {
  ...PLAN_DECLARATIONS,
  ...MISSION_DECLARATIONS,
  ...WORKER_DECLARATIONS,
  ...EXPLORE_DECLARATIONS,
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
 * Hides a tool the negotiated exposure strategy has not advertised to this
 * session, so `tools/list` matches `McpToolExposure.listedTools` exactly and a
 * `tools/call` for an unlisted tool never reaches its handler.
 *
 * `"full"` lists the whole role surface, `"deferred"` adds only what this
 * session discovered, and `"deferred-proxy"` stays at the fixed direct set.
 */
const visibleWhenListed = (exposure: McpToolExposure) =>
  McpServer.visibility((options: McpServer.MiddlewareOptions) =>
    Effect.gen(function* listedForSession() {
      const scope = yield* McpInvocationContext;
      const session = yield* McpSessionScope;
      return exposure
        .listedTools(session.sessionId, {
          kind: scope.kind,
          mode: scope.exposureMode,
        })
        .includes(options.target);
    })
  );

/**
 * Registers `PlanToolkit`, `MissionToolkit`, `WorkerToolkit`, and the
 * discovery toolkit behind one request-scope middleware, their per-role
 * visibility filters, and the negotiated exposure strategy.
 */
const registrationsLayer = (
  input: SaktiMcpOptions,
  requestScope: ReturnType<typeof scopeMiddleware>,
  exposureState: SaktiMcpToolExposure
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
  const listed = visibleWhenListed(exposureState.exposure);
  const domainHandlers = {
    ...makeExploreHandlers(executor, workspaceId),
    ...makeMissionHandlers(executor, workspaceId),
    ...makePlanHandlers(executor, workspaceId),
    ...makeWorkerHandlers(executor, workspaceId),
  };
  /**
   * Delegation target for `tool_call`, resolved once: the guarded handlers
   * read the request scope from the calling fiber, so one instance serves
   * every request without capturing a workspace.
   */
  const searchHandlers = Effect.gen(function* buildSearchHandlers() {
    const invoker = makeToolkitInvoker(yield* SaktiDomainToolkit);
    return makeToolSearchHandlers({
      exposure: exposureState.exposure,
      invoke: invoker.invoke,
      request: {
        kind: McpInvocationContext.pipe(Effect.map((scope) => scope.kind)) as
          unknown as Effect.Effect<McpWorkspaceKind>,
        mode: McpInvocationContext.pipe(
          Effect.map((scope) => scope.exposureMode)
        ) as unknown as Effect.Effect<McpToolExposureMode>,
        sessionId: McpSessionScope.pipe(
          Effect.map((scope) => scope.sessionId)
        ) as unknown as Effect.Effect<string>,
      },
    });
  });
  return Layer.mergeAll(
    McpServer.toolkit(PlanToolkit).pipe(
      Layer.provide(visibleTo(["plan"]).combine(listed).combine(requestScope).layer),
      Layer.provide(
        toToolkitLayer(
          PlanToolkit,
          PLAN_DECLARATIONS,
          makePlanHandlers(executor, workspaceId)
        )
      )
    ),
    McpServer.toolkit(MissionToolkit).pipe(
      Layer.provide(
        visibleTo(["mission"]).combine(listed).combine(requestScope).layer
      ),
      Layer.provide(
        toToolkitLayer(
          MissionToolkit,
          MISSION_DECLARATIONS,
          makeMissionHandlers(executor, workspaceId)
        )
      )
    ),
    McpServer.toolkit(WorkerToolkit).pipe(
      Layer.provide(
        visibleTo(["worker"]).combine(listed).combine(requestScope).layer
      ),
      Layer.provide(
        toToolkitLayer(
          WorkerToolkit,
          WORKER_DECLARATIONS,
          makeWorkerHandlers(executor, workspaceId)
        )
      )
    ),
    McpServer.toolkit(ExploreToolkit).pipe(
      Layer.provide(
        visibleTo(["plan", "mission"]).combine(listed).combine(requestScope).layer
      ),
      Layer.provide(
        toToolkitLayer(
          ExploreToolkit,
          EXPLORE_DECLARATIONS,
          makeExploreHandlers(executor, workspaceId)
        )
      )
    ),
    McpServer.toolkit(ToolSearchToolkit).pipe(
      Layer.provide(listed.combine(requestScope).layer),
      Layer.provide(
        toToolkitLayer(
          ToolSearchToolkit,
          toolSearchDeclarations,
          searchHandlers
        )
      ),
      Layer.provide(
        toToolkitLayer(
          SaktiDomainToolkit,
          DOMAIN_DECLARATIONS,
          domainHandlers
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
  McpServer.middleware<{
    provides: McpInvocationContext | McpSessionScope;
  }>()(
    Effect.succeed(
      (effect, { headers, sessionId }: McpServer.MiddlewareOptions) =>
        scopeMcpRequest({
          headers,
          historyStore: input.historyStore,
          token: input.token,
        }).pipe(
          Effect.mapError(scopeRejectionError),
          Effect.flatMap((scope) =>
            Effect.provideService(
              Effect.provideService(effect, McpInvocationContext, scope),
              McpSessionScope,
              { sessionId: sessionId ?? "" }
            )
          )
        )
    )
  );

/**
 * Mounts `/mcp` through `McpServer.layerHttp`.
 *
 * The layer carries no service requirements: the token, the history store used
 * to resolve workspace roles, the Mission executor, and the exposure state are
 * closed over at construction, so the transport can be built (and unit-tested)
 * from a bare `HttpRouter`.
 */
export const layerSaktiMcpHttp = (
  input: SaktiMcpOptions & { readonly exposure: SaktiMcpToolExposure }
) => {
  const requestScope = scopeMiddleware(input);
  return McpServer.layerHttp({
    allowSessionTermination: true,
    name: MCP_SERVER_NAME,
    path: input.path ?? MCP_PATH,
    protocols: MCP_PROTOCOLS,
    registrations: registrationsLayer(input, requestScope, input.exposure),
    version: MCP_SERVER_VERSION,
  });
};

/**
 * Builds the `McpServer.layerHttp` request handler once, for the lifetime of
 * the runtime.
 *
 * The exposure state the registrations use is remembered against the built
 * handler, so the route handler recovers the same session LRU from the handler
 * slot the chat server already threads through.
 */
export const createMcpHttpHandler = (
  input: SaktiMcpOptions
): Effect.Effect<McpStreamableHandler, never, Scope.Scope> => {
  const exposure = input.exposure ?? createMcpToolExposure();
  return HttpRouter.toHttpEffect(
    layerSaktiMcpHttp({ ...input, exposure })
  ).pipe(
    Effect.map((handler) => {
      const streamable = handler as unknown as McpStreamableHandler;
      TRANSPORT_EXPOSURE.set(streamable, exposure);
      return streamable;
    })
  ) as unknown as Effect.Effect<McpStreamableHandler, never, Scope.Scope>;
};

/** Per-request inputs for {@link handleMcpHttpRequest}. */
export interface McpHttpRouteRequest extends SaktiMcpOptions {
  readonly request: HttpServerRequest.HttpServerRequest;
  /** The built `McpServer.layerHttp` handler, when the runtime installed one. */
  readonly streamable: McpStreamableHandler | undefined;
}

/**
 * Exposure state of the transport serving this request.
 *
 * An explicit option wins; otherwise the state registered against the built
 * handler is used, so the SSE stream shares the session LRU its registrations
 * write to. A transport built elsewhere than `createMcpHttpHandler` gets the
 * shared fallback, which only ever backs an idle stream.
 */
const exposureFor = (input: McpHttpRouteRequest): SaktiMcpToolExposure => {
  if (input.exposure !== undefined) {
    return input.exposure;
  }
  const registered =
    input.streamable === undefined
      ? undefined
      : TRANSPORT_EXPOSURE.get(input.streamable);
  return registered ?? fallbackExposure();
};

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
        return withCors(
          openSseStream(
            exposureFor(input),
            request.headers[MCP_SESSION_ID_HEADER] ?? ""
          )
        );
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
