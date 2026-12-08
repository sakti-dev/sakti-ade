import http from "node:http";
import path from "node:path";

import * as NodeChildProcessSpawner from "@effect/platform-node-shared/NodeChildProcessSpawner";
import * as NodeFileSystem from "@effect/platform-node/NodeFileSystem";
import * as NodeHttpServer from "@effect/platform-node/NodeHttpServer";
import * as NodePath from "@effect/platform-node/NodePath";
import { Context, Effect, Exit, Layer, Scope } from "effect";
import { HttpServer } from "effect/http";
import { ServeError } from "effect/http/HttpServerError";

import { createHarnessInstaller } from "./harness/harness-installer.ts";
import type { CreateHarnessRegistryOptions } from "./harness/harness-registry.ts";
import { HistoryError } from "./history/history-store.ts";
import { HistoryStore } from "./history/history-store.ts";
import { ChatHub } from "./hub/chat-hub.ts";
import { createMcpHttpHandler } from "./mcp/mcp-http-server.ts";
import { ScriptRunner } from "./scripts/script-runner.ts";
import type { McpHandlerSlot } from "./server/chat-server.ts";
import { handleHttpRequest, makeToken } from "./server/chat-server.ts";

export interface RuntimeHandle {
  readonly port: number;
  readonly token: string;
  readonly httpUrl: string;
  readonly wsUrl: string;
  readonly worktreesRoot: string;
  readonly historyStore: Context.Service.Shape<typeof HistoryStore>;
}

export interface RuntimeOptions {
  readonly dbPath: string;
  /**
   * Harness executable, or a `.ts`/`.js`/`.mjs` script that stands in for both
   * registered harnesses (tests, custom harnesses).
   */
  readonly harnessScriptPath?: string | undefined;
  /** Registered harnesses; defaults to `vibe-acp` + `antigravity`. */
  readonly harnessOptions?:
    | Omit<
        CreateHarnessRegistryOptions,
        "binaryOverrides" | "harnessScriptPath"
      >
    | undefined;
  readonly token?: string | undefined;
  /**
   * Root for managed Mission worktrees. Defaults to `<db dir>/worktrees` so
   * Electron `userData` and temp-dir tests stay fully isolated.
   */
  readonly worktreesRoot?: string | undefined;
  /**
   * Root for app-managed ACP provider installs (`binary`/`npx`/`uvx` +
   * standalone `uv`). Defaults to `<db dir>/harnesses`.
   */
  readonly harnessesRoot?: string | undefined;
  /** Graceful-cancel unwind timeout; defaults to ~3s per spec. */
  readonly cancelUnwindTimeoutMs?: number | undefined;
  /**
   * Idle TTL (ms) for evicting a live ACP subprocess whose harness supports
   * native restore; defaults to `2 * 60 * 1000`.
   */
  readonly idleTimeoutMs?: number | undefined;
  /**
   * Idle TTL (ms) for harnesses without native restore; defaults to
   * `30 * 60 * 1000`.
   */
  readonly noResumeIdleTimeoutMs?: number | undefined;
  /**
   * Max time (ms) a workspace may stay pinned by in-flight work before the
   * idle reaper evicts it anyway; defaults to `4 * 60 * 60 * 1000`.
   */
  readonly maxIdlePinMs?: number | undefined;
  /**
   * Bound (ms) for each ACP handshake RPC (`initialize`, `session/new`,
   * `session/resume`, `session/load`); defaults to 30s.
   */
  readonly startupTimeoutMs?: number | undefined;
  /**
   * Replay-idle gap (ms) for `session/load` restore attempts; defaults to 2s.
   */
  readonly sessionLoadReplayIdleGapMs?: number | undefined;
  /**
   * Prompt inactivity watchdog override (ms) for fast tests; defaults to the
   * dialect's `promptInactivityTimeoutMs`.
   */
  readonly promptInactivityTimeoutMs?: number | undefined;
  /**
   * Post-settle hold safety bound (ms) override; defaults to the dialect's
   * `postSettleHoldTimeoutMs` (30min on Antigravity).
   */
  readonly postSettleHoldTimeoutMs?: number | undefined;
  /**
   * Post-settle quiet debounce (ms) override for fast tests; defaults to
   * 500ms.
   */
  readonly postSettleQuietDebounceMs?: number | undefined;
}

/** Phase 5 post-settle overrides forwarded to `ChatHub.layer`. */
const postSettleLayerOptions = (
  options: RuntimeOptions
): {
  readonly postSettleHoldTimeoutMs?: number | undefined;
  readonly postSettleQuietDebounceMs?: number | undefined;
} => ({
  ...(options.postSettleHoldTimeoutMs === undefined
    ? {}
    : { postSettleHoldTimeoutMs: options.postSettleHoldTimeoutMs }),
  ...(options.postSettleQuietDebounceMs === undefined
    ? {}
    : { postSettleQuietDebounceMs: options.postSettleQuietDebounceMs }),
});

export const startRuntime = (
  options: RuntimeOptions
): Effect.Effect<RuntimeHandle, HistoryError | ServeError, Scope.Scope> =>
  Effect.gen(function* () {
    const token = options.token ?? makeToken();
    const worktreesRoot =
      options.worktreesRoot ??
      path.join(path.dirname(options.dbPath), "worktrees");
    const harnessesRoot =
      options.harnessesRoot ??
      path.join(path.dirname(options.dbPath), "harnesses");
    const harnessInstaller =
      options.harnessOptions?.installer ??
      (options.harnessScriptPath === undefined
        ? createHarnessInstaller({ harnessesRoot })
        : undefined);
    // The listening port is only known after the layer is built, while the
    // ACP `session/new` mcpServers list is read lazily at first turn: a
    // mutable endpoint holder bridges the two without rebuilding layers.
    const mcpEndpoint = { httpUrl: "" };
    // `McpServer.layerHttp` is built from the runtime's own context once the
    // HTTP server exists (it needs the history store and the Mission executor),
    // so the `/mcp` route reads the handler from this slot per request.
    const mcp: McpHandlerSlot = {};
    const layer = HttpServer.serve(handleHttpRequest({ mcp, token })).pipe(
      Layer.provideMerge(
        NodeHttpServer.layer(() => http.createServer(), {
          port: 0,
          host: "127.0.0.1",
        })
      ),
      Layer.provideMerge(
        ChatHub.layer({
          ...(options.harnessScriptPath === undefined
            ? {}
            : { harnessScriptPath: options.harnessScriptPath }),
          ...(options.harnessOptions === undefined
            ? {}
            : { harnessOptions: options.harnessOptions }),
          ...(harnessInstaller === undefined ? {} : { harnessInstaller }),
          worktreesRoot,
          mcpServersFor: (workspaceId) =>
            mcpEndpoint.httpUrl.length === 0
              ? []
              : [
                  {
                    type: "http",
                    name: "sakti",
                    url: `${mcpEndpoint.httpUrl}/mcp`,
                    headers: [
                      { name: "x-sakti-token", value: token },
                      { name: "x-sakti-workspace-id", value: workspaceId },
                    ],
                  },
                ],
          ...(options.cancelUnwindTimeoutMs !== undefined
            ? { cancelUnwindTimeoutMs: options.cancelUnwindTimeoutMs }
            : {}),
          ...(options.idleTimeoutMs !== undefined
            ? { idleTimeoutMs: options.idleTimeoutMs }
            : {}),
          ...(options.noResumeIdleTimeoutMs !== undefined
            ? { noResumeIdleTimeoutMs: options.noResumeIdleTimeoutMs }
            : {}),
          ...(options.maxIdlePinMs !== undefined
            ? { maxIdlePinMs: options.maxIdlePinMs }
            : {}),
          ...(options.startupTimeoutMs !== undefined
            ? { startupTimeoutMs: options.startupTimeoutMs }
            : {}),
          ...(options.sessionLoadReplayIdleGapMs !== undefined
            ? { sessionLoadReplayIdleGapMs: options.sessionLoadReplayIdleGapMs }
            : {}),
          ...(options.promptInactivityTimeoutMs !== undefined
            ? { promptInactivityTimeoutMs: options.promptInactivityTimeoutMs }
            : {}),
          ...postSettleLayerOptions(options),
        })
      ),
      Layer.provideMerge(ScriptRunner.layer),
      Layer.provideMerge(HistoryStore.layer(options.dbPath)),
      Layer.provideMerge(NodeChildProcessSpawner.layer),
      Layer.provideMerge(NodeFileSystem.layer),
      Layer.provideMerge(NodePath.layer)
    );
    const context = yield* Layer.build(layer);
    const server = Context.get(context, HttpServer.HttpServer);
    const historyStore = Context.get(context, HistoryStore);
    const chatHub = Context.get(context, ChatHub);
    const scriptRunner = Context.get(context, ScriptRunner);
    // Installed before the endpoint is advertised, so no harness can reach
    // `/mcp` while the Streamable HTTP transport is still missing.
    mcp.current = yield* createMcpHttpHandler({
      historyStore,
      missionTools: chatHub.missionTools,
      token,
    });
    // Script lifecycle/output events ride the same WS broadcast as chat
    // events; the renderer filters by workspace and script name.
    scriptRunner.onEvent((event) => {
      void Effect.runPromise(chatHub.broadcast(event)).catch(() => {});
    });
    const address = server.address;
    const port = address._tag === "UnixPathAddress" ? 0 : address.port;
    mcpEndpoint.httpUrl = `http://127.0.0.1:${port}`;
    return {
      port,
      token,
      httpUrl: `http://127.0.0.1:${port}`,
      wsUrl: `ws://127.0.0.1:${port}/ws`,
      worktreesRoot,
      historyStore,
    };
  });

/**
 * Fire-and-forget runtime handle for Electron Main: the HTTP/WS server lives
 * in a manually-owned scope that stays open until `stop` is called.
 */
export const startRuntimeAsync = (
  options: RuntimeOptions
): Promise<RuntimeHandle & { readonly stop: () => Promise<void> }> =>
  Effect.gen(function* () {
    const scope = yield* Scope.make();
    const handle = yield* startRuntime(options).pipe(Scope.provide(scope));
    return {
      ...handle,
      stop: (): Promise<void> =>
        Effect.runPromise(Scope.close(scope, Exit.void)),
    };
  }).pipe(Effect.runPromise);
