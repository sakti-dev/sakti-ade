import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

import * as NodeChildProcessSpawner from "@effect/platform-node-shared/NodeChildProcessSpawner";
import * as NodeFileSystem from "@effect/platform-node/NodeFileSystem";
import * as NodeHttpServer from "@effect/platform-node/NodeHttpServer";
import * as NodePath from "@effect/platform-node/NodePath";
import { Context, Effect, Exit, Layer, Scope } from "effect";
import { HttpServer } from "effect/http";
import type { ServeError } from "effect/http/HttpServerError";

import {
  keepCodedbCurrent,
  resolveCodedbBinary,
} from "./codedb/codedb-bundle.ts";
import { codedbMcpServerFor } from "./codedb/codedb-workspace.ts";
import type { AcpMcpServer } from "./harness/acp-session-setup.ts";
import { createHarnessInstaller } from "./harness/harness-installer.ts";
import type { CreateHarnessRegistryOptions } from "./harness/harness-registry.ts";
import type { HistoryError, HistoryStore } from "./history/history-store.ts";
import { ChatHub } from "./hub/chat-hub.ts";
import { bootIdFor, prepareBootLogFiles } from "./logging/log-files.ts";
import { initLogger } from "./logging/logger.ts";
import { MCP_BRIDGE_ENV } from "./mcp/acp-mcp-stdio-bridge.ts";
import {
  createMcpHttpHandler,
  MCP_SERVER_NAME,
  MCP_TOOL_EXPOSURE_HEADER,
} from "./mcp/mcp-http-server.ts";
import type { McpToolExposureMode } from "./mcp/mcp-invocation-context.ts";
import { ScriptRunner } from "./scripts/script-runner.ts";
import type { McpHandlerSlot } from "./server/chat-server.ts";
import { handleHttpRequest, makeToken } from "./server/chat-server.ts";
import { TerminalManager } from "./terminal/terminal-manager.ts";

/** How a harness reaches the built-in `/mcp` endpoint. */
export type McpTransport = "http" | "stdio";

/**
 * The `sakti` MCP server entry a harness receives for one workspace.
 *
 * `stdio` exists for harnesses that cannot register HTTP MCP servers: they
 * spawn `acp-mcp-stdio-bridge.ts` instead, which relays newline-delimited
 * JSON-RPC to the same `/mcp` endpoint, so the tool surface is never
 * reimplemented.
 */
export type SaktiMcpServer =
  | AcpMcpServer
  | {
      readonly type: "stdio";
      readonly name: string;
      readonly command: string;
      readonly args: readonly string[];
      /** Extra environment for the child; omitted means inherit as-is. */
      readonly env?: Readonly<Record<string, string>> | undefined;
    };

/**
 * Bridge entry point for `stdio` harnesses: the packaged module when the
 * runtime runs from `dist`, otherwise the source Vite+ executes directly.
 *
 * Neither existing means the bridge was never built as a standalone entry, so
 * the error names the file to add instead of letting the harness fail to spawn.
 */
export const defaultMcpBridgePath = (): string => {
  const candidates = [
    new URL("mcp/acp-mcp-stdio-bridge.mjs", import.meta.url),
    new URL("mcp/acp-mcp-stdio-bridge.ts", import.meta.url),
  ];
  for (const candidate of candidates) {
    const bridge = fileURLToPath(candidate);
    if (fs.existsSync(bridge)) {
      return bridge;
    }
  }
  throw new Error(
    "The Sakti MCP stdio bridge is missing: add src/mcp/acp-mcp-stdio-bridge.ts to the @sakti-code/server vite.config.ts pack.entry list"
  );
};

export interface McpServerTarget {
  /** Workspace the harness's calls are scoped to. */
  readonly workspaceId: string;
  /** Sakti token the harness sends as `x-sakti-token`. */
  readonly token: string;
  /** Origin of the Sakti HTTP server, e.g. `http://127.0.0.1:4321`. */
  readonly endpoint: string;
  /** Transport the harness can speak; defaults to `http`. */
  readonly transport?: McpTransport | undefined;
  /** Exposure strategy to negotiate; omitted means the server default (`full`). */
  readonly exposure?: McpToolExposureMode | undefined;
  /** Override for the stdio bridge entry point. */
  readonly bridgePath?: string | undefined;
  /**
   * Workspace root the harness will run in (Plan, Mission, or Worker). When
   * omitted no `codedb` entry is advertised, which keeps every caller that
   * predates per-workspace routing unchanged.
   */
  readonly workspaceCwd?: string | undefined;
  /** Resolved `codedb` binary; omitted means discover one on this machine. */
  readonly codedbCommand?: string | undefined;
}

/**
 * `session/new` `mcpServers` for one workspace.
 *
 * The exposure header is only attached when a strategy was configured, so the
 * default `http` entry stays byte-identical for harnesses that never negotiate
 * one.
 *
 * `codedb` is appended only for a `workspaceCwd` that holds a repository, so a
 * harness working in a scratch or docs folder never pays for an index it cannot
 * use.
 */
export const mcpServersFor = (
  target: McpServerTarget
): readonly SaktiMcpServer[] => {
  if (target.endpoint.length === 0) {
    return [];
  }
  const url = `${target.endpoint}/mcp`;
  const { exposure } = target;
  const servers: SaktiMcpServer[] = [];
  if (target.transport === "stdio") {
    servers.push({
      args: [target.bridgePath ?? defaultMcpBridgePath()],
      command: process.execPath,
      env: {
        [MCP_BRIDGE_ENV.endpoint]: url,
        [MCP_BRIDGE_ENV.token]: target.token,
        [MCP_BRIDGE_ENV.workspaceId]: target.workspaceId,
        ...(exposure === undefined
          ? {}
          : { [MCP_BRIDGE_ENV.toolExposure]: exposure }),
      },
      name: MCP_SERVER_NAME,
      type: "stdio",
    });
  } else {
    servers.push({
      headers: [
        { name: "x-sakti-token", value: target.token },
        { name: "x-sakti-workspace-id", value: target.workspaceId },
        ...(exposure === undefined
          ? []
          : [{ name: MCP_TOOL_EXPOSURE_HEADER, value: exposure }]),
      ],
      name: MCP_SERVER_NAME,
      type: "http",
      url,
    });
  }
  if (target.workspaceCwd !== undefined) {
    const codedb = codedbMcpServerFor({
      cwd: target.workspaceCwd,
      ...(target.codedbCommand === undefined
        ? {}
        : { codedbCommand: target.codedbCommand }),
    });
    if (codedb !== undefined) {
      servers.push(codedb);
    }
  }
  return servers;
};

export interface RuntimeHandle {
  readonly port: number;
  readonly token: string;
  readonly httpUrl: string;
  readonly wsUrl: string;
  readonly worktreesRoot: string;
  /** Directory holding this boot's NDJSON logs. */
  readonly logsDir: string;
  /** This boot's server NDJSON file (also `server-current.ndjson`). */
  readonly serverLogPath: string;
  /** This boot's UI NDJSON file (also `ui-current.ndjson`). */
  readonly uiLogPath: string;
  readonly historyStore: Context.Service.Shape<typeof HistoryStore>;
}

export interface RuntimeOptions {
  readonly dbPath: string;
  /**
   * Root for per-boot NDJSON log files (`server-<bootId>.ndjson`, the
   * `server-current.ndjson` symlink, same for `ui-*`). Defaults to
   * `<db dir>/.logs`; Electron passes its own app data / repo `.logs`.
   */
  readonly logsDir?: string | undefined;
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
  /**
   * Transport harnesses use for the built-in `/mcp` server; defaults to
   * `http`. `stdio` spawns the bridge so stdio-only harnesses still reach it.
   */
  readonly mcpTransport?: McpTransport | undefined;
  /**
   * Exposure strategy advertised to harnesses; omitted means the server
   * default (`full`), which lists every role tool inline.
   */
  readonly mcpToolExposure?: McpToolExposureMode | undefined;
  /** Override for the `stdio` bridge entry point; defaults to the package. */
  readonly mcpBridgePath?: string | undefined;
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
  Effect.gen(function* startRuntime() {
    // Per-boot NDJSON logs come first: everything after this line logs into
    // this boot's file. A logging-setup failure must not block the boot — the
    // logger keeps its legacy console fallback until the next start.
    const logsDir =
      options.logsDir ?? path.join(path.dirname(options.dbPath), ".logs");
    const bootId = bootIdFor();
    const serverLogPath = path.join(logsDir, `server-${bootId}.ndjson`);
    const uiLogPath = path.join(logsDir, `ui-${bootId}.ndjson`);
    try {
      prepareBootLogFiles({ logsDir, bootId });
      initLogger({ filePath: serverLogPath });
    } catch {
      // Keep the console fallback; the boot file just stays absent.
    }
    // Managed `codedb`: seed `~/.sakti/tools/bin` from the app bundle, then
    // keep it current in the background for the life of the runtime scope.
    // Never blocks startup, and the hourly timers stop when the scope closes.
    yield* Effect.acquireRelease(
      Effect.sync(() => keepCodedbCurrent()),
      (updater) => Effect.sync(() => updater.stop())
    );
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
          // ACP forwards `mcpServers` as JSON, so a `stdio` entry reaches the
          // harness unchanged even though `ChatHub` narrows the list type to
          // `AcpMcpServer`.
          mcpServersFor: (workspaceId, workspaceCwd) =>
            mcpServersFor({
              endpoint: mcpEndpoint.httpUrl,
              ...(options.mcpBridgePath === undefined
                ? {}
                : { bridgePath: options.mcpBridgePath }),
              ...(options.mcpToolExposure === undefined
                ? {}
                : { exposure: options.mcpToolExposure }),
              ...(options.mcpTransport === undefined
                ? {}
                : { transport: options.mcpTransport }),
              // Re-resolved per session so a `codedb` installed (or updated)
              // after boot is the one a new harness gets.
              ...(workspaceCwd === undefined
                ? {}
                : {
                    codedbCommand: resolveCodedbBinary()?.path,
                    workspaceCwd,
                  }),
              token,
              workspaceId,
            }) as unknown as readonly AcpMcpServer[],
          ...(options.cancelUnwindTimeoutMs === undefined
            ? {}
            : { cancelUnwindTimeoutMs: options.cancelUnwindTimeoutMs }),
          ...(options.idleTimeoutMs === undefined
            ? {}
            : { idleTimeoutMs: options.idleTimeoutMs }),
          ...(options.noResumeIdleTimeoutMs === undefined
            ? {}
            : { noResumeIdleTimeoutMs: options.noResumeIdleTimeoutMs }),
          ...(options.maxIdlePinMs === undefined
            ? {}
            : { maxIdlePinMs: options.maxIdlePinMs }),
          ...(options.startupTimeoutMs === undefined
            ? {}
            : { startupTimeoutMs: options.startupTimeoutMs }),
          ...(options.sessionLoadReplayIdleGapMs === undefined
            ? {}
            : {
                sessionLoadReplayIdleGapMs: options.sessionLoadReplayIdleGapMs,
              }),
          ...(options.promptInactivityTimeoutMs === undefined
            ? {}
            : { promptInactivityTimeoutMs: options.promptInactivityTimeoutMs }),
          ...postSettleLayerOptions(options),
        })
      ),
      Layer.provideMerge(ScriptRunner.layer),
      Layer.provideMerge(TerminalManager.layer()),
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
    const terminalManager = Context.get(context, TerminalManager);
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
    terminalManager.onEvent((event) => {
      void Effect.runPromise(chatHub.broadcast(event)).catch(() => {});
    });
    const { address } = server;
    const port = address._tag === "UnixPathAddress" ? 0 : address.port;
    mcpEndpoint.httpUrl = `http://127.0.0.1:${port}`;
    return {
      port,
      token,
      httpUrl: `http://127.0.0.1:${port}`,
      wsUrl: `ws://127.0.0.1:${port}/ws`,
      worktreesRoot,
      logsDir,
      serverLogPath,
      uiLogPath,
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
  Effect.gen(function* startRuntimeAsync() {
    const scope = yield* Scope.make();
    const handle = yield* startRuntime(options).pipe(Scope.provide(scope));
    return {
      ...handle,
      stop: (): Promise<void> =>
        Effect.runPromise(Scope.close(scope, Exit.void)),
    };
  }).pipe(Effect.runPromise);
