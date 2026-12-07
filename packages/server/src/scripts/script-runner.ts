import path from "node:path";

import { Context, Effect, Exit, Layer, Scope, Schema, Stream } from "effect";
import { ChildProcess, ChildProcessSpawner } from "effect/process";

import type { HistoryError } from "../history/history-store.ts";
import { HistoryStore } from "../history/history-store.ts";
import type {
  ScriptLaunchDto,
  ScriptOutputEvent,
  ScriptState,
  ScriptStateDto,
  ScriptStatusEvent,
  ServerEvent,
  WorkspaceScriptsDto,
} from "../protocol.ts";
import { readScriptsConfig } from "./scripts-config.ts";

export class ScriptRunnerError extends Schema.TaggedError<ScriptRunnerError>()(
  "ScriptRunnerError",
  {
    code: Schema.String,
    message: Schema.String,
  }
) {}

const MAX_BUFFERED_CHUNKS = 2000;
const KILL_GRACE_MS = 1500;
const KILL_AFTER_KILL_MS = 1000;

const shellForPlatform = (): {
  readonly command: string;
  readonly args: readonly string[];
} =>
  process.platform === "win32"
    ? { args: ["/c"], command: "cmd" }
    : { args: ["-c"], command: "sh" };

const runKey = (workspaceId: string, scriptName: string): string =>
  `${workspaceId}\u0000${scriptName}`;

interface ScriptRun {
  readonly workspaceId: string;
  readonly scriptName: string;
  state: ScriptState;
  exitCode: number | undefined;
  output: string[];
  handle: ChildProcessSpawner.ChildProcessHandle | null;
  scope: Scope.Closeable | null;
}

export type ScriptRunnerEvent = ScriptOutputEvent | ScriptStatusEvent;

export class ScriptRunner extends Context.Service<
  ScriptRunner,
  {
    /** Declared scripts plus live states for one workspace. */
    readonly listScripts: (
      workspaceId: string
    ) => Effect.Effect<WorkspaceScriptsDto, ScriptRunnerError | HistoryError>;
    readonly start: (
      workspaceId: string,
      scriptName: string
    ) => Effect.Effect<ScriptStateDto, ScriptRunnerError | HistoryError>;
    readonly stop: (
      workspaceId: string,
      scriptName: string
    ) => Effect.Effect<ScriptStateDto, ScriptRunnerError | HistoryError>;
    readonly restart: (
      workspaceId: string,
      scriptName: string
    ) => Effect.Effect<ScriptStateDto, ScriptRunnerError | HistoryError>;
    /** Kills every running script of a workspace (archive/delete teardown). */
    readonly killWorkspace: (workspaceId: string) => Effect.Effect<void>;
    /** Kills every running script (app exit / layer teardown). */
    readonly killAll: () => Effect.Effect<void>;
    /** Subscribes to script output/status events; returns an unsubscriber. */
    readonly onEvent: (
      listener: (event: ScriptRunnerEvent) => void
    ) => () => void;
  }
>()("@sakti/ScriptRunner") {
  static readonly layer = Layer.effect(
    ScriptRunner,
    Effect.gen(function* () {
      const historyStore = yield* HistoryStore;
      const spawner = yield* ChildProcessSpawner.ChildProcessSpawner;
      // Fibers outliving script HTTP requests (output readers, exit watchers)
      // are forked here; the run scope only holds the child process itself.
      const layerScope = yield* Scope.Scope;

      const runs = new Map<string, ScriptRun>();
      const listeners = new Set<(event: ScriptRunnerEvent) => void>();

      const emit = (event: ScriptRunnerEvent): void => {
        for (const listener of listeners) {
          listener(event);
        }
      };

      const emitStatus = (run: ScriptRun): void => {
        emit({
          script: run.scriptName,
          state: run.state,
          ...(run.exitCode !== undefined ? { exitCode: run.exitCode } : {}),
          type: "script.status",
          workspaceId: run.workspaceId,
        });
      };

      const stateDto = (
        run: ScriptRun | undefined,
        scriptName: string
      ): ScriptStateDto =>
        run === undefined
          ? { script: scriptName, state: "idle" }
          : {
              script: run.scriptName,
              state: run.state,
              ...(run.exitCode !== undefined ? { exitCode: run.exitCode } : {}),
            };

      const getRun = (
        workspaceId: string,
        scriptName: string
      ): ScriptRun | undefined => runs.get(runKey(workspaceId, scriptName));

      const resolveWorkspaceScript = (
        workspaceId: string,
        scriptName: string
      ): Effect.Effect<
        { readonly cwd: string; readonly script: ScriptLaunchDto },
        ScriptRunnerError | HistoryError
      > =>
        Effect.gen(function* () {
          const location =
            yield* historyStore.getWorkspaceLocation(workspaceId);
          if (location === null) {
            return yield* new ScriptRunnerError({
              code: "unknown_workspace",
              message: `unknown workspace: ${workspaceId}`,
            });
          }
          const script = readScriptsConfig(location.cwd).find(
            (candidate) => candidate.name === scriptName
          );
          if (script === undefined) {
            return yield* new ScriptRunnerError({
              code: "unknown_script",
              message: `script not declared in .agents/scripts.json: ${scriptName}`,
            });
          }
          return { cwd: location.cwd, script };
        });

      const recordOutput = (
        run: ScriptRun,
        stream: "stdout" | "stderr",
        chunk: string
      ): void => {
        run.output.push(chunk);
        if (run.output.length > MAX_BUFFERED_CHUNKS) {
          run.output.shift();
        }
        emit({
          data: chunk,
          script: run.scriptName,
          stream,
          type: "script.output",
          workspaceId: run.workspaceId,
        });
      };

      const closeRunScope = (run: ScriptRun): Effect.Effect<void> =>
        Effect.gen(function* () {
          const { scope } = run;
          run.scope = null;
          if (scope !== null) {
            yield* Effect.ignore(Scope.close(scope, Exit.void));
          }
        });

      const finishRun = (run: ScriptRun, exitCode: number | undefined) =>
        Effect.gen(function* () {
          if (run.state === "running") {
            run.state = "exited";
            run.exitCode = exitCode;
            emitStatus(run);
          }
          yield* closeRunScope(run);
        });

      const consumeStream = (
        run: ScriptRun,
        stream: ChildProcessSpawner.ChildProcessHandle["stdout"],
        streamKind: "stdout" | "stderr"
      ): Effect.Effect<void> =>
        stream
          .pipe(
            Stream.decodeText(),
            Stream.runForEach((chunk) =>
              Effect.sync(() => recordOutput(run, streamKind, chunk))
            )
          )
          .pipe(Effect.ignore);

      const killRun = (run: ScriptRun): Effect.Effect<void> =>
        Effect.gen(function* () {
          if (run.state === "running") {
            run.state = "idle";
            run.exitCode = undefined;
            emitStatus(run);
          }
          const { handle } = run;
          if (handle === null) {
            yield* closeRunScope(run);
            return;
          }
          yield* Effect.ignore(handle.kill({ killSignal: "SIGTERM" }));
          const exited = yield* Effect.race(
            Effect.as(handle.exitStatus, true),
            Effect.as(Effect.sleep(KILL_GRACE_MS), false)
          ).pipe(Effect.catch(() => Effect.succeed(true)));
          if (!exited) {
            yield* Effect.ignore(handle.kill({ killSignal: "SIGKILL" }));
            yield* Effect.race(
              handle.exitStatus,
              Effect.sleep(KILL_AFTER_KILL_MS)
            ).pipe(Effect.ignore);
          }
          yield* closeRunScope(run);
        });

      const start = (
        workspaceId: string,
        scriptName: string
      ): Effect.Effect<ScriptStateDto, ScriptRunnerError | HistoryError> =>
        Effect.gen(function* () {
          const existing = getRun(workspaceId, scriptName);
          if (existing !== undefined && existing.state === "running") {
            // Idempotent: a second Start cannot double-spawn the script.
            return stateDto(existing, scriptName);
          }
          const { cwd, script } = yield* resolveWorkspaceScript(
            workspaceId,
            scriptName
          );
          const run: ScriptRun = {
            exitCode: undefined,
            handle: null,
            output: [],
            scope: null,
            scriptName,
            state: "running",
            workspaceId,
          };
          const scope = yield* Scope.make();
          run.scope = scope;
          const resolvedCwd =
            script.cwd === undefined
              ? path.resolve(cwd)
              : path.resolve(cwd, script.cwd);
          const rootResolved = path.resolve(cwd);
          if (
            resolvedCwd !== rootResolved &&
            !resolvedCwd.startsWith(`${rootResolved}${path.sep}`)
          ) {
            return yield* new ScriptRunnerError({
              code: "invalid_cwd",
              message: `script cwd escapes workspace root: ${script.cwd}`,
            });
          }
          const shell = shellForPlatform();
          const command = ChildProcess.make(
            shell.command,
            [...shell.args, script.command],
            {
              cwd: resolvedCwd,
            }
          );
          const proc = yield* spawner
            .spawn(command)
            .pipe(Scope.provide(scope))
            .pipe(
              Effect.catchTag("PlatformError", (error) =>
                Effect.gen(function* () {
                  yield* closeRunScope(run);
                  runs.delete(runKey(workspaceId, scriptName));
                  return yield* new ScriptRunnerError({
                    code: "spawn_failed",
                    message: error.message,
                  });
                })
              )
            );
          run.handle = proc;
          runs.set(runKey(workspaceId, scriptName), run);

          yield* consumeStream(run, proc.stdout, "stdout").pipe(
            Effect.forkIn(scope)
          );
          yield* consumeStream(run, proc.stderr, "stderr").pipe(
            Effect.forkIn(scope)
          );
          yield* proc.exitStatus.pipe(
            Effect.flatMap((status) =>
              Effect.suspend(() => {
                const exitCode =
                  status._tag === "Exited" ? status.code : undefined;
                // Transition skipped when teardown already marked it idle.
                return finishRun(run, exitCode);
              })
            ),
            Effect.ignore,
            Effect.forkIn(layerScope)
          );
          emitStatus(run);
          return stateDto(run, scriptName);
        });

      const stop = (
        workspaceId: string,
        scriptName: string
      ): Effect.Effect<ScriptStateDto, ScriptRunnerError | HistoryError> =>
        Effect.gen(function* () {
          const run = getRun(workspaceId, scriptName);
          if (run === undefined || run.state !== "running") {
            return stateDto(run, scriptName);
          }
          yield* killRun(run);
          return stateDto(run, scriptName);
        });

      const restart = (
        workspaceId: string,
        scriptName: string
      ): Effect.Effect<ScriptStateDto, ScriptRunnerError | HistoryError> =>
        Effect.gen(function* () {
          const run = getRun(workspaceId, scriptName);
          if (run !== undefined && run.state === "running") {
            yield* killRun(run);
          }
          return yield* start(workspaceId, scriptName);
        });

      const listScripts = (
        workspaceId: string
      ): Effect.Effect<WorkspaceScriptsDto, ScriptRunnerError | HistoryError> =>
        Effect.gen(function* () {
          const location =
            yield* historyStore.getWorkspaceLocation(workspaceId);
          if (location === null) {
            return yield* new ScriptRunnerError({
              code: "unknown_workspace",
              message: `unknown workspace: ${workspaceId}`,
            });
          }
          const scripts = readScriptsConfig(location.cwd);
          const knownStates = new Map<string, ScriptRun>();
          for (const run of runs.values()) {
            if (run.workspaceId === workspaceId) {
              knownStates.set(run.scriptName, run);
            }
          }
          return {
            scripts,
            states: scripts.map((script) =>
              stateDto(knownStates.get(script.name), script.name)
            ),
            workspaceId,
          };
        });

      const runningRuns = (workspaceId?: string): ScriptRun[] => {
        const matches: ScriptRun[] = [];
        for (const run of runs.values()) {
          if (
            run.state === "running" &&
            (workspaceId === undefined || run.workspaceId === workspaceId)
          ) {
            matches.push(run);
          }
        }
        return matches;
      };

      const killWorkspace = (workspaceId: string): Effect.Effect<void> =>
        Effect.forEach(runningRuns(workspaceId), (run) => killRun(run), {
          discard: true,
        });

      const killAll = (): Effect.Effect<void> =>
        Effect.forEach(runningRuns(), (run) => killRun(run), {
          discard: true,
        });

      // App exit / layer teardown must not orphan script child processes.
      yield* Effect.addFinalizer(() => killAll());

      return {
        killAll,
        killWorkspace,
        listScripts,
        onEvent: (listener: (event: ScriptRunnerEvent) => void) => {
          listeners.add(listener);
          return () => {
            listeners.delete(listener);
          };
        },
        restart,
        start,
        stop,
      };
    })
  );
}

export type ScriptServerEvent = Extract<
  ServerEvent,
  { type: "script.output" | "script.status" }
>;
