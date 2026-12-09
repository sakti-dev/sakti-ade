import fs from "node:fs";
import path from "node:path";

import { Context, Effect, Layer, Schema, Scope } from "effect";

import type { HistoryError } from "../history/history-store.ts";
import { HistoryStore } from "../history/history-store.ts";
import type {
  ScriptLaunchDto,
  ScriptOutputEvent,
  ScriptState,
  ScriptStateDto,
  ScriptStatusEvent,
  WorkspaceScriptsDto,
} from "../protocol.ts";
import { TerminalManager } from "../terminal/terminal-manager.ts";
import { readScriptsConfig, resolveScriptMode } from "./scripts-config.ts";

export class ScriptRunnerError extends Schema.TaggedError<ScriptRunnerError>()(
  "ScriptRunnerError",
  {
    code: Schema.String,
    message: Schema.String,
  }
) {}

export const scriptTerminalId = (
  workspaceId: string,
  scriptName: string
): string => `script:${workspaceId}:${scriptName}`;

const runKey = (workspaceId: string, scriptName: string): string =>
  `${workspaceId}\u0000${scriptName}`;

interface ScriptRun {
  readonly workspaceId: string;
  readonly scriptName: string;
  readonly terminalId: string;
  startedAt: number;
  state: ScriptState;
  exitCode: number | undefined;
  durationMs: number | undefined;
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
      const terminalManager = yield* TerminalManager;
      const layerScope = yield* Scope.Scope;

      const runs = new Map<string, ScriptRun>();
      const runsByTerminalId = new Map<string, ScriptRun>();
      const listeners = new Set<(event: ScriptRunnerEvent) => void>();

      const emit = (event: ScriptRunnerEvent): void => {
        for (const listener of listeners) {
          listener(event);
        }
      };

      const emitStatus = (run: ScriptRun): void => {
        emit({
          ...(run.durationMs !== undefined
            ? { durationMs: run.durationMs }
            : {}),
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
              ...(run.durationMs !== undefined
                ? { durationMs: run.durationMs }
                : {}),
              script: run.scriptName,
              state: run.state,
              ...(run.exitCode !== undefined ? { exitCode: run.exitCode } : {}),
            };

      const getRun = (
        workspaceId: string,
        scriptName: string
      ): ScriptRun | undefined => runs.get(runKey(workspaceId, scriptName));

      // Sync PTY output and exit events (including Ctrl+C or terminal kill)
      // directly back into script state and `script.status` / `script.output`.
      const unsubscribeTerminals = terminalManager.onEvent((event) => {
        const run = runsByTerminalId.get(event.terminalId);
        if (!run) {
          return;
        }
        if (event.type === "terminal.output") {
          emit({
            data: event.data,
            script: run.scriptName,
            stream: "stdout",
            type: "script.output",
            workspaceId: run.workspaceId,
          });
          return;
        }
        if (event.deleted) {
          if (run.state === "running") {
            run.state = "idle";
            run.exitCode = undefined;
            run.durationMs = undefined;
            emitStatus(run);
          }
          return;
        }
        if (event.status === "exited" && run.state === "running") {
          run.state = "exited";
          run.exitCode = event.exitCode;
          run.durationMs = Math.max(0, Date.now() - run.startedAt);
          emitStatus(run);
        }
      });

      yield* Scope.addFinalizer(
        layerScope,
        Effect.sync(() => {
          unsubscribeTerminals();
          runs.clear();
          runsByTerminalId.clear();
        })
      );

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
              message: `Unknown workspace: ${workspaceId}`,
            });
          }
          const scripts = readScriptsConfig(location.cwd);
          const script = scripts.find((s) => s.name === scriptName);
          if (script === undefined) {
            return yield* new ScriptRunnerError({
              code: "unknown_script",
              message: `Script "${scriptName}" is not declared in .agents/sakti.json`,
            });
          }
          return { cwd: location.cwd, script };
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
              message: `Unknown workspace: ${workspaceId}`,
            });
          }
          const scripts = readScriptsConfig(location.cwd);
          const states: ScriptStateDto[] = scripts.map((s) =>
            stateDto(getRun(workspaceId, s.name), s.name)
          );
          return {
            hasAgentsScripts:
              fs.existsSync(path.join(location.cwd, ".agents", "sakti.json")) ||
              fs.existsSync(path.join(location.cwd, ".agents", "scripts.json")),
            scripts,
            states,
            workspaceId,
          };
        });

      const start = (
        workspaceId: string,
        scriptName: string
      ): Effect.Effect<ScriptStateDto, ScriptRunnerError | HistoryError> =>
        Effect.gen(function* () {
          const existing = getRun(workspaceId, scriptName);
          if (existing !== undefined && existing.state === "running") {
            return stateDto(existing, scriptName);
          }
          const { cwd, script } = yield* resolveWorkspaceScript(
            workspaceId,
            scriptName
          );
          const terminalId = scriptTerminalId(workspaceId, scriptName);
          const resolvedCwd =
            script.cwd === undefined
              ? cwd
              : path.resolve(cwd, script.cwd);

          const run: ScriptRun = {
            durationMs: undefined,
            exitCode: undefined,
            scriptName,
            startedAt: Date.now(),
            state: "running",
            terminalId,
            workspaceId,
          };
          runs.set(runKey(workspaceId, scriptName), run);
          runsByTerminalId.set(terminalId, run);
          emitStatus(run);

          yield* terminalManager
            .openTerminal({
              command: script.command,
              cwd: resolvedCwd,
              id: terminalId,
              kind: "script",
              name: scriptName,
              scriptMode: resolveScriptMode(script),
              workspaceId,
            })
            .pipe(
              Effect.mapError(
                (err) =>
                  new ScriptRunnerError({
                    code: err._tag === "TerminalError" ? err.code : "spawn_failed",
                    message: err.message,
                  })
              ),
              Effect.tapError(() =>
                Effect.sync(() => {
                  run.state = "exited";
                  run.exitCode = 1;
                  emitStatus(run);
                })
              )
            );

          return stateDto(run, scriptName);
        });

      const stop = (
        workspaceId: string,
        scriptName: string
      ): Effect.Effect<ScriptStateDto, ScriptRunnerError | HistoryError> =>
        Effect.gen(function* () {
          yield* resolveWorkspaceScript(workspaceId, scriptName);
          const existing = getRun(workspaceId, scriptName);
          if (existing === undefined) {
            return stateDto(undefined, scriptName);
          }
          if (existing.state === "running") {
            existing.state = "idle";
            existing.exitCode = undefined;
            emitStatus(existing);
          }
          yield* Effect.ignore(terminalManager.killTerminal(existing.terminalId));
          return stateDto(existing, scriptName);
        });

      const restart = (
        workspaceId: string,
        scriptName: string
      ): Effect.Effect<ScriptStateDto, ScriptRunnerError | HistoryError> =>
        Effect.gen(function* () {
          yield* stop(workspaceId, scriptName);
          return yield* start(workspaceId, scriptName);
        });

      const killWorkspace = (workspaceId: string): Effect.Effect<void> =>
        Effect.gen(function* () {
          const toKill: ScriptRun[] = [];
          for (const [key, run] of runs.entries()) {
            if (run.workspaceId === workspaceId) {
              runs.delete(key);
              runsByTerminalId.delete(run.terminalId);
              toKill.push(run);
            }
          }
          for (const run of toKill) {
            yield* Effect.ignore(terminalManager.killTerminal(run.terminalId));
          }
        });

      const killAll = (): Effect.Effect<void> =>
        Effect.sync(() => {
          runs.clear();
          runsByTerminalId.clear();
        });

      const onEvent = (
        listener: (event: ScriptRunnerEvent) => void
      ): (() => void) => {
        listeners.add(listener);
        return () => {
          listeners.delete(listener);
        };
      };

      return ScriptRunner.of({
        killAll,
        killWorkspace,
        listScripts,
        onEvent,
        restart,
        start,
        stop,
      });
    })
  );
}
