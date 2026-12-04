import { Deferred, Effect, Schema, Scope, Stream } from "effect";
import { ChildProcess, ChildProcessSpawner } from "effect/process";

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
  { message: Schema.String },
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

export interface AcpConnection {
  readonly prompt: (text: string) => Effect.Effect<AcpPromptResult, AcpConnectionError>;
}

export const connect = (options: {
  readonly command: ChildProcess.Command;
  readonly onNotification: (notification: AcpNotificationFrame) => Effect.Effect<void>;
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
          Effect.fail(new AcpConnectionError({ message: error.message })),
        ),
      );

    const pending = new Map<number, Deferred.Deferred<unknown, AcpConnectionError>>();
    let nextRequestId = 1;

    const failAllPending = (message: string): Effect.Effect<void> =>
      Effect.sync(() => {
        for (const [id, deferred] of pending.entries()) {
          pending.delete(id);
          Deferred.doneUnsafe(deferred, Effect.fail(new AcpConnectionError({ message })));
        }
      });

    const handleLine = (line: string): Effect.Effect<void, AcpConnectionError> =>
      Effect.gen(function* () {
        const frame = yield* Effect.try({
          try: () => JSON.parse(line) as JsonRpcFrame,
          catch: () => new AcpConnectionError({ message: "malformed harness frame" }),
        });
        if (frame.method !== undefined) {
          yield* options.onNotification({ method: frame.method, params: frame.params });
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
        Effect.catchCause(() => failAllPending("harness stdout failed")),
        Effect.forkScoped,
      );

    yield* proc.exitCode.pipe(
      Effect.flatMap(() => failAllPending("harness process exited")),
      Effect.forkScoped,
    );

    const write = (frame: object): Effect.Effect<void, AcpConnectionError> =>
      Stream.make(textEncoder.encode(`${JSON.stringify(frame)}\n`)).pipe(
        Stream.run(proc.stdin),
        Effect.mapError(
          () => new AcpConnectionError({ message: "failed to write to harness stdin" }),
        ),
      );

    const request = (method: string, params: unknown): Effect.Effect<unknown, AcpConnectionError> =>
      Effect.gen(function* () {
        const id = nextRequestId;
        nextRequestId += 1;
        const deferred = yield* Deferred.make<unknown, AcpConnectionError>();
        pending.set(id, deferred);
        yield* write({ jsonrpc: "2.0", id, method, params });
        return yield* Deferred.await(deferred);
      });

    const prompt = (text: string): Effect.Effect<AcpPromptResult, AcpConnectionError> =>
      Effect.gen(function* () {
        const result = yield* request("session/prompt", {
          sessionId: "mock-session-1",
          prompt: [{ type: "text", text }],
        });
        return yield* Effect.try({
          try: () => Schema.decodeUnknownSync(PromptResultSchema)(result) as AcpPromptResult,
          catch: () => new AcpConnectionError({ message: "invalid prompt result" }),
        });
      });

    return { prompt };
  });

export const harnessCommand = (scriptPath: string): ChildProcess.Command =>
  scriptPath.endsWith(".ts") || scriptPath.endsWith(".js") || scriptPath.endsWith(".mjs")
    ? ChildProcess.make({})`${process.execPath} ${scriptPath}`
    : ChildProcess.make({})`${scriptPath}`;
