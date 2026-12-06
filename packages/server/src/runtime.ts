import http from "node:http";

import * as NodeChildProcessSpawner from "@effect/platform-node-shared/NodeChildProcessSpawner";
import * as NodeFileSystem from "@effect/platform-node/NodeFileSystem";
import * as NodeHttpServer from "@effect/platform-node/NodeHttpServer";
import * as NodePath from "@effect/platform-node/NodePath";
import { Context, Effect, Exit, Layer, Scope } from "effect";
import { HttpServer } from "effect/http";
import { ServeError } from "effect/http/HttpServerError";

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
  readonly historyStore: Context.Service.Shape<typeof HistoryStore>;
}

export interface RuntimeOptions {
  readonly dbPath: string;
  readonly harnessScriptPath: string;
  readonly token?: string | undefined;
  /** Graceful-cancel unwind timeout; defaults to ~3s per spec. */
  readonly cancelUnwindTimeoutMs?: number | undefined;
  /**
   * Dialect hook (Ticket 05, `agy`): drop pre-compaction `usage_update`
   * frames during `/compact` and reset `used` on success.
   */
  readonly compactionUsageIsStale?: boolean | undefined;
}

export const startRuntime = (
  options: RuntimeOptions
): Effect.Effect<RuntimeHandle, HistoryError | ServeError, Scope.Scope> =>
  Effect.gen(function* () {
    const token = options.token ?? makeToken();
    const layer = HttpServer.serve(handleHttpRequest({ token })).pipe(
      Layer.provideMerge(
        NodeHttpServer.layer(() => http.createServer(), {
          port: 0,
          host: "127.0.0.1",
        })
      ),
      Layer.provideMerge(
        ChatHub.layer({
          harnessScriptPath: options.harnessScriptPath,
          ...(options.cancelUnwindTimeoutMs !== undefined
            ? { cancelUnwindTimeoutMs: options.cancelUnwindTimeoutMs }
            : {}),
          ...(options.compactionUsageIsStale !== undefined
            ? { compactionUsageIsStale: options.compactionUsageIsStale }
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
    return {
      port,
      token,
      httpUrl: `http://127.0.0.1:${port}`,
      wsUrl: `ws://127.0.0.1:${port}/ws`,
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
