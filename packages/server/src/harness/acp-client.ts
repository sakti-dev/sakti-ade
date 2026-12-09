import { Deferred, Effect, Queue, Schema, Scope, Stream } from "effect";
import { ChildProcess, ChildProcessSpawner } from "effect/process";

import type { ConfigOptionDto } from "../protocol.ts";
import { extractConfigOptions } from "./acp-config-options.ts";
import { dialectForHarnessId, type AcpDialect } from "./acp-dialect.ts";
import {
  makeAcpReplayIdleTracker,
  setupAcpSession,
  type AcpMcpServer,
  type AcpSessionStarted,
} from "./acp-session-setup.ts";
import type { HarnessLaunchSpec } from "./launch-spec.ts";
import { makeProcessContainment } from "./process-containment.ts";

/**
 * A live ACP harness subprocess speaking newline-delimited JSON-RPC over
 * stdio. Requests correlate by incrementing id; notifications (frames with
 * no `id`) are forwarded to the supplied handler.
 */

export interface AcpNotificationFrame {
  readonly method: string;
  readonly params: unknown;
}

export interface AcpPromptResult {
  readonly stopReason: string;
}

export class AcpConnectionError extends Schema.TaggedError<AcpConnectionError>()(
  "AcpConnectionError",
  { message: Schema.String, code: Schema.optional(Schema.Number) },
) {}

interface JsonRpcFrame {
  readonly jsonrpc?: string;
  readonly id?: number | null;
  readonly method?: string;
  readonly params?: unknown;
  readonly result?: unknown;
  readonly error?: { readonly code: number; readonly message: string };
}

const PromptResultSchema = Schema.Struct({ stopReason: Schema.String });

const textEncoder = new TextEncoder();

/**
 * Prompt inactivity watchdog loop: fails with `AcpConnectionError` once
 * `timeoutMs` has passed since the last `session/update` activity, provided
 * no permission/elicitation request (which pauses the clock) is in flight.
 * Never succeeds; raced against the awaited prompt response.
 */
const promptInactivityWatchdog = (
  timeoutMs: number,
  readActivityAt: () => number | undefined,
  countPendingRequests: () => number,
): Effect.Effect<never, AcpConnectionError> =>
  Effect.gen(function* () {
    while (true) {
      const idleFor = Date.now() - (readActivityAt() ?? Date.now());
      const remaining = timeoutMs - idleFor;
      if (remaining <= 0 && countPendingRequests() === 0) {
        return yield* new AcpConnectionError({
          message: "prompt timed out due to inactivity",
        });
      }
      yield* Effect.sleep(Math.min(Math.max(remaining, 25), 250));
    }
  });

/** Standing instructions handed to a freshly created or restored session. */
export interface AcpEnsureSessionOptions {
  /**
   * Role boundaries & `/mcp` tool instructions for the workspace/phase.
   * `meta-append` dialects receive it on `session/new._meta`; `first-turn-prefix`
   * dialects and restored (`load`/`resume`) connections frame it once before
   * the prompt unless `suppressInlineDirective` is true.
   */
  readonly roleDirective?: string | undefined;
  /** Skip inline prompt framing when the turn text itself already carries the phase brief. */
  readonly suppressInlineDirective?: boolean | undefined;
  /**
   * Conversation context restored from SQLite. `meta-append` dialects receive
   * it on `session/new._meta`; `first-turn-prefix` dialects get it framed onto
   * the first prompt instead.
   */
  readonly instructions?: string | undefined;
  /**
   * Delta conversation context from intervening turns on another harness
   * (Phase 7 `A -> B -> A`): framed onto the first prompt even when
   * `setupAcpSession` reattaches (`session/load` / `session/resume`).
   */
  readonly reattachDeltaInstructions?: string | undefined;
}

export interface AcpConnection {
  readonly ensureSession: (
    options?: AcpEnsureSessionOptions,
  ) => Effect.Effect<AcpSessionStarted, AcpConnectionError>;
  readonly prompt: (text: string) => Effect.Effect<AcpPromptResult, AcpConnectionError>;
  /**
   * Graceful cancellation: notifies the agent via the ACP `session/cancel`
   * notification without killing the warm subprocess. The in-flight
   * `session/prompt` request then unwinds on its own.
   */
  readonly cancel: () => Effect.Effect<void, AcpConnectionError>;
  /**
   * Live config change via ACP `session/set_config_option`; resolves with the
   * updated `configOptions` when the harness returns them.
   */
  readonly setConfigOption: (
    configId: string,
    value: string,
  ) => Effect.Effect<ConfigOptionDto[], AcpConnectionError>;
  /**
   * False once the harness subprocess has exited (or its stdio pipes died):
   * `request` fails fast instead of hanging on a dead process.
   */
  readonly isAlive: () => boolean;
}

const attachStderrLogger = (
  stderr: ChildProcessSpawner.ChildProcessHandle["stderr"],
): Effect.Effect<() => string, never, Scope.Scope> =>
  Effect.gen(function* () {
    const lines: string[] = [];
    yield* stderr
      .pipe(
        Stream.decodeText(),
        Stream.splitLines,
        Stream.runForEach((line) =>
          Effect.sync(() => {
            if (line.trim().length > 0) {
              lines.push(line);
              if (lines.length > 20) {
                lines.shift();
              }
              console.error("[acp-client:stderr]", line);
            }
          }),
        ),
      )
      .pipe(Effect.ignore, Effect.forkScoped);
    return () => (lines.length > 0 ? `: ${lines.slice(-3).join(" | ")}` : "");
  });

export const connect = (options: {
  readonly command: ChildProcess.Command;
  readonly cwd?: string | undefined;
  readonly savedSessionId?: string | null | undefined;
  /** Built-in `/mcp` servers handed to `session/new` (role-scoped). */
  readonly mcpServers?: readonly AcpMcpServer[] | undefined;
  /**
   * Composable dialect hooks. Defaults to `vibe-acp` so single-harness callers
   * (and the mock harness) keep working unchanged.
   */
  readonly dialect?: AcpDialect | undefined;
  readonly onAttachChange?: ((attaching: boolean) => void) | undefined;
  /**
   * Invoked exactly once when the harness subprocess exits (or its stdio
   * pipes terminate fatally). Idempotent: a recycled/replaced connection
   * never re-triggers it.
   */
  readonly onExit?:
    | ((info: {
        readonly exitCode: number | null;
        readonly message: string;
      }) => Effect.Effect<void>)
    | undefined;
  readonly onNotification: (notification: AcpNotificationFrame) => Effect.Effect<void>;
  readonly onRequest?: (method: string, params: unknown) => Effect.Effect<unknown>;
  /**
   * Bound (ms) for each handshake RPC (`initialize`, `session/new`,
   * `session/resume`, `session/load`); defaults to 30s.
   */
  readonly startupTimeoutMs?: number | undefined;
  /**
   * Replay-idle gap (ms) for `session/load` restore attempts; defaults to 2s.
   */
  readonly sessionLoadReplayIdleGapMs?: number | undefined;
  /**
   * Prompt inactivity watchdog override (ms): an active `session/prompt` that
   * goes silent for this long fails with `AcpConnectionError`. Defaults to the
   * dialect's `promptInactivityTimeoutMs` (15min on Antigravity, off on
   * `vibe-acp`).
   */
  readonly promptInactivityTimeoutMs?: number | undefined;
  /**
   * Invoked when a provisional (replay-idle) `session/load` response is later
   * followed by the real one carrying `configOptions`.
   */
  readonly onLateConfigOptions?:
    | ((configOptions: readonly ConfigOptionDto[]) => Effect.Effect<void>)
    | undefined;
  /**
   * Downgrade a bypass `mode` on session open to the harness's own
   * accept-edits choice, so `execute` / `search` calls still emit
   * `session/request_permission` and reach the server-side guards. Omitted (or
   * `false`) leaves the harness default alone.
   */
  readonly downgradeBypassMode?: boolean | undefined;
}): Effect.Effect<
  AcpConnection,
  AcpConnectionError,
  Scope.Scope | ChildProcessSpawner.ChildProcessSpawner
> =>
  Effect.gen(function* () {
    const spawner = yield* ChildProcessSpawner.ChildProcessSpawner;
    const connectionScope = yield* Scope.Scope;
    // Descendant process containment: the harness runs as its own process
    // group leader (cgroup-leased on Linux when possible), and closing this
    // connection's scope reaps the entire tree — see process-containment.ts.
    const containment = makeProcessContainment(options.command);
    const proc = yield* spawner.spawn(containment.command).pipe(
      Effect.catchTag("PlatformError", (error) =>
        Effect.suspend(() => {
          containment.dispose();
          return Effect.fail(new AcpConnectionError({ message: error.message }));
        }),
      ),
    );
    containment.setPid(Number(proc.pid));
    // Registered after the spawn's own release, so on scope close this tree
    // teardown runs first, while the leader is still walkable in /proc.
    yield* containment.addFinalizer(connectionScope);

    const stderrTail = yield* attachStderrLogger(proc.stderr);

    const pending = new Map<number, Deferred.Deferred<unknown, AcpConnectionError>>();
    let nextRequestId = 1;

    // `session/load` replay tracking: while a reattach is in progress, every
    // `session/update` is replay traffic and feeds the replay-idle race.
    const replayTracker = makeAcpReplayIdleTracker();
    let reattaching = false;
    // Prompt inactivity watchdog state: `lastPromptActivityAt` is reset on
    // every `session/update` and while an `onRequest` (permission /
    // elicitation) call is in flight the watchdog is paused.
    let lastPromptActivityAt: number | undefined;
    let pendingRequestCalls = 0;

    const failAllPending = (message: string): Effect.Effect<void> =>
      Effect.sync(() => {
        for (const [id, deferred] of pending.entries()) {
          pending.delete(id);
          Deferred.doneUnsafe(deferred, Effect.fail(new AcpConnectionError({ message })));
        }
      });

    // Liveness is latched: once the subprocess exits (or a stdio pipe dies
    // fatally) `alive` stays false and `onExit` fires exactly once.
    let alive = true;
    let exitNotified = false;
    const markExited = (exitCode: number | null, message: string): Effect.Effect<void> =>
      Effect.gen(function* () {
        if (!alive) {
          return;
        }
        alive = false;
        yield* failAllPending(message);
        if (!exitNotified) {
          exitNotified = true;
          if (options.onExit !== undefined) {
            yield* options.onExit({ exitCode, message });
          }
        }
      });

    const handleLine = (line: string): Effect.Effect<void, AcpConnectionError, Scope.Scope> =>
      Effect.gen(function* () {
        const frame = yield* Effect.try({
          try: () => JSON.parse(line) as JsonRpcFrame,
          catch: () => new AcpConnectionError({ message: "malformed harness frame" }),
        });
        if (frame.method !== undefined) {
          if (frame.id !== undefined && frame.id !== null && options.onRequest) {
            const reqId = frame.id;
            pendingRequestCalls += 1;
            yield* options.onRequest(frame.method, frame.params).pipe(
              Effect.flatMap((result) => write({ jsonrpc: "2.0", id: reqId, result })),
              Effect.catch(() =>
                write({
                  jsonrpc: "2.0",
                  id: reqId,
                  error: { code: -32000, message: "permission handler failed" },
                }),
              ),
              Effect.ensuring(
                Effect.sync(() => {
                  pendingRequestCalls -= 1;
                  // A permission/elicitation reply resumes agent work: the
                  // inactivity clock restarts here.
                  lastPromptActivityAt = Date.now();
                }),
              ),
              Effect.forkScoped,
            );
            return;
          }
          if (frame.method === "session/update") {
            if (reattaching) {
              replayTracker.noteReplayActivity();
            }
            lastPromptActivityAt = Date.now();
          }
          yield* options.onNotification({
            method: frame.method,
            params: frame.params,
          });
          return;
        }
        if (typeof frame.id === "number") {
          const deferred = pending.get(frame.id);
          if (deferred === undefined) {
            return;
          }
          pending.delete(frame.id);
          if (frame.error !== undefined) {
            Deferred.doneUnsafe(
              deferred,
              Effect.fail(new AcpConnectionError({ message: frame.error.message })),
            );
          } else {
            Deferred.doneUnsafe(deferred, Effect.succeed(frame.result));
          }
        }
      });

    yield* proc.stdout
      .pipe(Stream.decodeText(), Stream.splitLines, Stream.runForEach(handleLine))
      .pipe(
        Effect.catchCause((cause) => {
          console.error("[acp-client] stdout failed", String(cause));
          return markExited(null, "harness stdout failed");
        }),
        Effect.forkScoped,
      );

    yield* proc.exitCode.pipe(
      Effect.flatMap((code) => {
        console.error("[acp-client] harness process exited", {
          exitCode: code,
        });
        return markExited(code, `harness process exited (code ${String(code)})${stderrTail()}`);
      }),
      Effect.forkScoped,
    );

    const stdinQueue = yield* Queue.unbounded<Uint8Array>();

    yield* Stream.fromQueue(stdinQueue).pipe(
      Stream.run(proc.stdin),
      Effect.catchCause(() => markExited(null, "harness stdin failed")),
      Effect.forkScoped,
    );

    const write = (frame: object): Effect.Effect<void, AcpConnectionError> =>
      Effect.suspend(() => {
        if (!alive) {
          return Effect.fail(new AcpConnectionError({ message: "harness process is not alive" }));
        }
        return Queue.offer(stdinQueue, textEncoder.encode(`${JSON.stringify(frame)}\n`)).pipe(
          Effect.asVoid,
          Effect.mapError(
            () =>
              new AcpConnectionError({
                message: "failed to write to harness stdin",
              }),
          ),
        );
      });

    const request = (
      method: string,
      params: unknown,
      inactivityTimeoutMs?: number | undefined,
    ): Effect.Effect<unknown, AcpConnectionError> =>
      Effect.gen(function* () {
        if (!alive) {
          return yield* new AcpConnectionError({
            message: "harness process is not alive",
          });
        }
        const id = nextRequestId;
        nextRequestId += 1;
        const deferred = yield* Deferred.make<unknown, AcpConnectionError>();
        pending.set(id, deferred);
        yield* write({ jsonrpc: "2.0", id, method, params });
        if (inactivityTimeoutMs === undefined) {
          return yield* Deferred.await(deferred);
        }
        // Prompt inactivity watchdog: while this request is active, silence
        // (no `session/update`, no in-flight permission/elicitation call)
        // longer than `inactivityTimeoutMs` fails the prompt so the hub can
        // settle and recycle instead of hanging forever.
        lastPromptActivityAt = Date.now();
        const watchdog = promptInactivityWatchdog(
          inactivityTimeoutMs,
          () => lastPromptActivityAt,
          () => pendingRequestCalls,
        );
        // raceFirst: the watchdog *fails* the prompt on inactivity, so the
        // first completion (success or failure) must win the race.
        return yield* Effect.raceFirst(Deferred.await(deferred), watchdog).pipe(
          Effect.ensuring(
            Effect.sync(() => {
              pending.delete(id);
              lastPromptActivityAt = undefined;
            }),
          ),
        );
      });

    let startedSession: AcpSessionStarted | null = null;
    const cwd = options.cwd ?? process.cwd();
    const dialect = options.dialect ?? dialectForHarnessId("vibe-acp");
    // Standing role directive and SQLite handoff framed once per connection
    // when `session/new._meta` doesn't carry them (`vibe-acp`) or when a
    // saved session is restored via `session/load` / `session/resume`.
    let pendingDirective: string | null = null;
    let pendingHandoff: string | null = null;
    let forceInlinePrefix = false;

    const ensureSession = (
      sessionOptions?: AcpEnsureSessionOptions,
    ): Effect.Effect<AcpSessionStarted, AcpConnectionError> =>
      Effect.gen(function* () {
        if (startedSession !== null) {
          return startedSession;
        }
        const directiveRaw = sessionOptions?.roleDirective?.trim() ?? "";
        const normalizedDirective = directiveRaw.length > 0 ? directiveRaw : null;
        const instructions = sessionOptions?.instructions?.trim() ?? "";
        const fallbackInstructions = instructions.length > 0 ? instructions : null;
        const deltaRaw = sessionOptions?.reattachDeltaInstructions?.trim() ?? "";
        const deltaInstructions = deltaRaw.length > 0 ? deltaRaw : null;
        const suppressInline = sessionOptions?.suppressInlineDirective === true;
        const combinedMetaInstructions = [normalizedDirective, fallbackInstructions]
          .filter((part): part is string => part !== null)
          .join("\n\n");
        const started = yield* setupAcpSession({
          cwd,
          savedSessionId: options.savedSessionId,
          ...(options.downgradeBypassMode === undefined
            ? {}
            : { downgradeBypassMode: options.downgradeBypassMode }),
          ...(options.mcpServers === undefined ? {} : { mcpServers: options.mcpServers }),
          ...(dialect.clientCapabilities === undefined
            ? {}
            : { clientCapabilities: dialect.clientCapabilities }),
          ...(combinedMetaInstructions.length === 0
            ? {}
            : { instructions: combinedMetaInstructions }),
          instructionsDelivery: dialect.instructionsDelivery,
          request,
          resumePreference: dialect.resumePreference,
          ...(dialect.sessionLost === undefined ? {} : { sessionLost: dialect.sessionLost }),
          errorMessage: (error) => error.message,
          ...(options.startupTimeoutMs === undefined
            ? {}
            : { startupTimeoutMs: options.startupTimeoutMs }),
          ...(options.sessionLoadReplayIdleGapMs === undefined
            ? {}
            : {
                sessionLoadReplayIdleGapMs: options.sessionLoadReplayIdleGapMs,
              }),
          timeoutError: (message) => new AcpConnectionError({ message }),
          replayTracker,
          loadScope: connectionScope,
          ...(options.onLateConfigOptions === undefined
            ? {}
            : { onLateConfigOptions: options.onLateConfigOptions }),
          onAttachChange: (attaching) => {
            reattaching = attaching;
            if (attaching) {
              replayTracker.reset();
            }
            options.onAttachChange?.(attaching);
          },
        });
        startedSession = started;
        if (started.kind !== "new") {
          // A reattached session (`session/load`/`session/resume`) did not run
          // `session/new._meta`: deliver the active role directive once and
          // append any delta turns from other harnesses (Phase 7 `A -> B -> A`).
          pendingDirective = suppressInline ? null : normalizedDirective;
          pendingHandoff = deltaInstructions;
          forceInlinePrefix = pendingDirective !== null || pendingHandoff !== null;
        } else if (dialect.instructionsDelivery === "first-turn-prefix") {
          pendingDirective = suppressInline ? null : normalizedDirective;
          pendingHandoff = fallbackInstructions;
          forceInlinePrefix = pendingDirective !== null || pendingHandoff !== null;
        } else {
          pendingDirective = null;
          pendingHandoff = null;
          forceInlinePrefix = false;
        }
        return started;
      });

    /**
     * Applies first-turn directive and handoff framing once per connection
     * without intercepting slash commands (`/compact`, etc.).
     */
    const frameFirstTurn = (text: string): string => {
      if (text.trim().startsWith("/")) {
        return text;
      }
      if (
        (pendingDirective === null && pendingHandoff === null) ||
        (dialect.instructionsDelivery !== "first-turn-prefix" && !forceInlinePrefix)
      ) {
        pendingDirective = null;
        pendingHandoff = null;
        forceInlinePrefix = false;
        return text;
      }
      const sections: string[] = [];
      if (pendingDirective !== null) {
        sections.push(
          `[Role Directive — follow these role rules and MCP tool instructions]\n${pendingDirective}`,
        );
      }
      if (pendingHandoff !== null) {
        sections.push(
          `Previous conversation context (restored after harness session reset):\n${pendingHandoff}`,
        );
      }
      pendingDirective = null;
      pendingHandoff = null;
      forceInlinePrefix = false;
      return `${sections.join("\n\n")}\n\nCurrent user message:\n${text}`;
    };

    const cancel = (): Effect.Effect<void, AcpConnectionError> => {
      const session = startedSession;
      if (session === null) {
        return Effect.void;
      }
      // ACP `session/cancel` is a client→agent notification: no id, no reply.
      return write({
        jsonrpc: "2.0",
        method: "session/cancel",
        params: { sessionId: session.sessionId },
      });
    };

    /** One `session/prompt` round-trip with the already-framed prompt text. */
    const promptOnce = (
      framedText: string,
    ): Effect.Effect<AcpPromptResult, AcpConnectionError> =>
      Effect.gen(function* promptOnce() {
        const session = yield* ensureSession();
        const inactivityTimeoutMs =
          options.promptInactivityTimeoutMs ?? dialect.promptInactivityTimeoutMs;
        const result = yield* request(
          "session/prompt",
          {
            sessionId: session.sessionId,
            prompt: [{ type: "text", text: framedText }],
          },
          inactivityTimeoutMs,
        );
        return yield* Effect.try({
          try: () => Schema.decodeUnknownSync(PromptResultSchema)(result) as AcpPromptResult,
          catch: () => new AcpConnectionError({ message: "invalid prompt result" }),
        });
      });

    /**
     * A reattached session can still hold the ghost of a turn that was
     * interrupted mid-flight ("A turn is already running"): cancel the stale
     * turn and retry the prompt once. Framing happens before the first attempt
     * because `frameFirstTurn` consumes the pending directive exactly once.
     */
    const prompt = (text: string): Effect.Effect<AcpPromptResult, AcpConnectionError> =>
      Effect.gen(function* prompt() {
        const framed = frameFirstTurn(text);
        const attempt = () => promptOnce(framed);
        return yield* attempt().pipe(
          Effect.catch((error: AcpConnectionError) =>
            /turn is already running/iu.test(error.message)
              ? Effect.flatMap(cancel(), attempt)
              : Effect.fail(error),
          ),
        );
      });

    const setConfigOption = (
      configId: string,
      value: string,
    ): Effect.Effect<ConfigOptionDto[], AcpConnectionError> =>
      Effect.gen(function* () {
        const session = yield* ensureSession();
        const result = yield* request("session/set_config_option", {
          sessionId: session.sessionId,
          configId,
          value,
        });
        return extractConfigOptions(result);
      });

    return {
      ensureSession,
      prompt,
      cancel,
      setConfigOption,
      isAlive: () => alive,
    };
  });

/**
 * Builds the spawn command for a resolved harness launch spec. A spec carries
 * the exact command/args (including a conditional
 * `--dangerously-skip-permissions`) and, for dialects that must isolate their
 * environment (`agy`), the scrubbed environment to use verbatim.
 */
export const harnessCommand = (spec: HarnessLaunchSpec): ChildProcess.Command => {
  console.log("[acp-client] spawning harness", {
    command: spec.command,
    args: spec.args,
    envOverrides: spec.env === undefined ? 0 : Object.keys(spec.env).length,
  });
  return ChildProcess.make(spec.command, [...spec.args], spec.env ? { env: spec.env } : {});
};
