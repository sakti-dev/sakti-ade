import http from "node:http";
import path from "node:path";

import * as NodeChildProcessSpawner from "@effect/platform-node-shared/NodeChildProcessSpawner";
import * as NodeFileSystem from "@effect/platform-node/NodeFileSystem";
import * as NodeHttpServer from "@effect/platform-node/NodeHttpServer";
import * as NodePath from "@effect/platform-node/NodePath";
import { Context, Effect, Exit, Layer, Scope } from "effect";
import { HttpServer } from "effect/http";
import { ServeError } from "effect/http/HttpServerError";

import type { CreateHarnessRegistryOptions } from "./harness/harness-registry.ts";
import { HistoryError } from "./history/history-store.ts";
import { HistoryStore } from "./history/history-store.ts";
import { ChatHub } from "./hub/chat-hub.ts";
import { ScriptRunner } from "./scripts/script-runner.ts";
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
  /** Graceful-cancel unwind timeout; defaults to ~3s per spec. */
  readonly cancelUnwindTimeoutMs?: number | undefined;
}

export const startRuntime = (
  options: RuntimeOptions
): Effect.Effect<RuntimeHandle, HistoryError | ServeError, Scope.Scope> =>
  Effect.gen(function* () {
    const token = options.token ?? makeToken();
    const worktreesRoot =
      options.worktreesRoot ??
      path.join(path.dirname(options.dbPath), "worktrees");
    // The listening port is only known after the layer is built, while the
    // ACP `session/new` mcpServers list is read lazily at first turn: a
    // mutable endpoint holder bridges the two without rebuilding layers.
    const mcpEndpoint = { httpUrl: "" };
    const layer = HttpServer.serve(handleHttpRequest({ token })).pipe(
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
