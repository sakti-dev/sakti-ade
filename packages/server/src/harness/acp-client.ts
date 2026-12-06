import { Deferred, Effect, Queue, Schema, Scope, Stream } from "effect";
import { ChildProcess, ChildProcessSpawner } from "effect/process";

import type { ConfigOptionDto } from "../protocol.ts";
import { extractConfigOptions } from "./acp-config-options.ts";
import { dialectForHarnessId, type AcpDialect } from "./acp-dialect.ts";
import {
  setupAcpSession,
  type AcpMcpServer,
  type AcpSessionStarted,
} from "./acp-session-setup.ts";
import type { HarnessLaunchSpec } from "./launch-spec.ts";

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
  { message: Schema.String, code: Schema.optional(Schema.Number) }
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

/** Standing instructions handed to a freshly created session. */
export interface AcpEnsureSessionOptions {
  /**
   * Conversation context restored from SQLite. `meta-append` dialects receive
   * it on `session/new._meta`; `first-turn-prefix` dialects get it framed onto
   * the first prompt instead.
   */
  readonly instructions?: string | undefined;
}

export interface AcpConnection {
  readonly ensureSession: (
    options?: AcpEnsureSessionOptions
  ) => Effect.Effect<AcpSessionStarted, AcpConnectionError>;
  readonly prompt: (
    text: string
  ) => Effect.Effect<AcpPromptResult, AcpConnectionError>;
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
    value: string
  ) => Effect.Effect<ConfigOptionDto[], AcpConnectionError>;
}

const attachStderrLogger = (
  stderr: ChildProcessSpawner.ChildProcessHandle["stderr"]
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
          })
        )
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
  readonly onNotification: (
    notification: AcpNotificationFrame
  ) => Effect.Effect<void>;
  readonly onRequest?: (
    method: string,
    params: unknown
  ) => Effect.Effect<unknown>;
}): Effect.Effect<
  AcpConnection,
  AcpConnectionError,
  Scope.Scope | ChildProcessSpawner.ChildProcessSpawner
> =>
  Effect.gen(function* () {
    const spawner = yield* ChildProcessSpawner.ChildProcessSpawner;
    const proc = yield* spawner
      .spawn(options.command)
      .pipe(
        Effect.catchTag("PlatformError", (error) =>
          Effect.fail(new AcpConnectionError({ message: error.message }))
        )
      );

    const stderrTail = yield* attachStderrLogger(proc.stderr);

    const pending = new Map<
      number,
      Deferred.Deferred<unknown, AcpConnectionError>
    >();
    let nextRequestId = 1;

    const failAllPending = (message: string): Effect.Effect<void> =>
      Effect.sync(() => {
        for (const [id, deferred] of pending.entries()) {
          pending.delete(id);
          Deferred.doneUnsafe(
            deferred,
            Effect.fail(new AcpConnectionError({ message }))
          );
        }
      });

    const handleLine = (
      line: string
    ): Effect.Effect<void, AcpConnectionError, Scope.Scope> =>
      Effect.gen(function* () {
        const frame = yield* Effect.try({
          try: () => JSON.parse(line) as JsonRpcFrame,
          catch: () =>
            new AcpConnectionError({ message: "malformed harness frame" }),
        });
        if (frame.method !== undefined) {
          if (
            frame.id !== undefined &&
            frame.id !== null &&
            options.onRequest
          ) {
            const reqId = frame.id;
            yield* options.onRequest(frame.method, frame.params).pipe(
              Effect.flatMap((result) =>
                write({ jsonrpc: "2.0", id: reqId, result })
              ),
              Effect.catch(() =>
                write({
                  jsonrpc: "2.0",
                  id: reqId,
                  error: { code: -32000, message: "permission handler failed" },
                })
              ),
              Effect.forkScoped
            );
            return;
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
              Effect.fail(
                new AcpConnectionError({ message: frame.error.message })
              )
            );
          } else {
            Deferred.doneUnsafe(deferred, Effect.succeed(frame.result));
          }
        }
      });

    yield* proc.stdout
      .pipe(
        Stream.decodeText(),
        Stream.splitLines,
        Stream.runForEach(handleLine)
      )
      .pipe(
        Effect.catchCause((cause) => {
          console.error("[acp-client] stdout failed", String(cause));
          return failAllPending("harness stdout failed");
        }),
        Effect.forkScoped
      );

    yield* proc.exitCode.pipe(
      Effect.flatMap((code) => {
        console.error("[acp-client] harness process exited", {
          exitCode: code,
        });
        return failAllPending(
          `harness process exited (code ${String(code)})${stderrTail()}`
        );
      }),
      Effect.forkScoped
    );

    const stdinQueue = yield* Queue.unbounded<Uint8Array>();

    yield* Stream.fromQueue(stdinQueue).pipe(
      Stream.run(proc.stdin),
      Effect.catchCause(() => failAllPending("harness stdin failed")),
      Effect.forkScoped
    );

    const write = (frame: object): Effect.Effect<void, AcpConnectionError> =>
      Queue.offer(
        stdinQueue,
        textEncoder.encode(`${JSON.stringify(frame)}\n`)
      ).pipe(
        Effect.asVoid,
        Effect.mapError(
          () =>
            new AcpConnectionError({
              message: "failed to write to harness stdin",
            })
        )
      );

    const request = (
      method: string,
      params: unknown
    ): Effect.Effect<unknown, AcpConnectionError> =>
      Effect.gen(function* () {
        const id = nextRequestId;
        nextRequestId += 1;
        const deferred = yield* Deferred.make<unknown, AcpConnectionError>();
        pending.set(id, deferred);
        yield* write({ jsonrpc: "2.0", id, method, params });
        return yield* Deferred.await(deferred);
      });

    let startedSession: AcpSessionStarted | null = null;
    const cwd = options.cwd ?? process.cwd();
    const dialect = options.dialect ?? dialectForHarnessId("vibe-acp");
    // Standing instructions are delivered exactly once per session: through
    // `session/new._meta` for `meta-append` dialects, or framed onto the first
    // prompt for `first-turn-prefix` dialects.
    let pendingInstructions: string | null = null;

    const ensureSession = (
      sessionOptions?: AcpEnsureSessionOptions
    ): Effect.Effect<AcpSessionStarted, AcpConnectionError> =>
      Effect.gen(function* () {
        if (startedSession !== null) {
          return startedSession;
        }
        const instructions = sessionOptions?.instructions?.trim() ?? "";
        pendingInstructions = instructions.length > 0 ? instructions : null;
        const started = yield* setupAcpSession({
          cwd,
          savedSessionId: options.savedSessionId,
          ...(options.mcpServers === undefined
            ? {}
            : { mcpServers: options.mcpServers }),
          ...(dialect.clientCapabilities === undefined
            ? {}
            : { clientCapabilities: dialect.clientCapabilities }),
          ...(pendingInstructions === null
            ? {}
            : { instructions: pendingInstructions }),
          instructionsDelivery: dialect.instructionsDelivery,
          request,
          resumePreference: dialect.resumePreference,
          ...(dialect.sessionLost === undefined
            ? {}
            : { sessionLost: dialect.sessionLost }),
          errorMessage: (error) => error.message,
          onAttachChange: options.onAttachChange,
        });
        startedSession = started;
        if (started.kind !== "new") {
          // A reattached session (`session/load`/`session/resume`) already
          // carries the conversation; framing the handoff onto its first
          // prompt would duplicate history.
          pendingInstructions = null;
        }
        return started;
      });

    /**
     * Applies the dialect's first-turn instruction framing (once) so a fresh
     * `session/new` still receives the SQLite handoff on `vibe-acp`, where
     * `session/new._meta` is not supported.
     */
    const frameFirstTurn = (text: string): string => {
      if (
        pendingInstructions === null ||
        dialect.instructionsDelivery !== "first-turn-prefix"
      ) {
        pendingInstructions = null;
        return text;
      }
      const instructions = pendingInstructions;
      pendingInstructions = null;
      return `Previous conversation context (restored after harness session reset):\n${instructions}\n\nCurrent user message:\n${text}`;
    };

    const prompt = (
      text: string
    ): Effect.Effect<AcpPromptResult, AcpConnectionError> =>
      Effect.gen(function* () {
        const session = yield* ensureSession();
        const result = yield* request("session/prompt", {
          sessionId: session.sessionId,
          prompt: [{ type: "text", text: frameFirstTurn(text) }],
        });
        return yield* Effect.try({
          try: () =>
            Schema.decodeUnknownSync(PromptResultSchema)(
              result
            ) as AcpPromptResult,
          catch: () =>
            new AcpConnectionError({ message: "invalid prompt result" }),
        });
      });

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

    const setConfigOption = (
      configId: string,
      value: string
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

    return { ensureSession, prompt, cancel, setConfigOption };
  });

/**
 * Builds the spawn command for a resolved harness launch spec. A spec carries
 * the exact command/args (including a conditional
 * `--dangerously-skip-permissions`) and, for dialects that must isolate their
 * environment (`agy`), the scrubbed environment to use verbatim.
 */
export const harnessCommand = (
  spec: HarnessLaunchSpec
): ChildProcess.Command => {
  console.log("[acp-client] spawning harness", {
    command: spec.command,
    args: spec.args,
    envOverrides: spec.env === undefined ? 0 : Object.keys(spec.env).length,
  });
  return ChildProcess.make(spec.command, [...spec.args], {
    ...(spec.env ? { env: spec.env } : {}),
  });
};
