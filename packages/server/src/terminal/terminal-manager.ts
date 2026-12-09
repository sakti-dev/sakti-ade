import { randomUUID } from "node:crypto";
import { createRequire } from "node:module";
import path from "node:path";

import { Context, Effect, Layer, Schema, Scope } from "effect";

import type { HistoryError } from "../history/history-store.ts";
import { HistoryStore } from "../history/history-store.ts";
import type {
  ScriptMode,
  TerminalKind,
  TerminalOutputEvent,
  TerminalSessionDto,
  TerminalStatus,
  TerminalStatusEvent,
  WorkspaceTerminalsDto,
} from "../protocol.ts";

export class TerminalError extends Schema.TaggedError<TerminalError>()(
  "TerminalError",
  {
    code: Schema.String,
    message: Schema.String,
  }
) {}

export interface PtyProcess {
  readonly pid: number;
  readonly onData: (listener: (data: string) => void) => { dispose: () => void };
  readonly onExit: (
    listener: (event: { exitCode: number; signal?: number }) => void
  ) => { dispose: () => void };
  readonly write: (data: string) => void;
  readonly resize: (cols: number, rows: number) => void;
  readonly kill: (signal?: string) => void;
}

export interface PtySpawnOptions {
  readonly command: string;
  readonly args: readonly string[];
  readonly cwd: string;
  readonly cols: number;
  readonly rows: number;
  readonly env: Record<string, string>;
}

export type PtySpawner = (options: PtySpawnOptions) => PtyProcess;

export interface OpenTerminalInput {
  readonly workspaceId: string;
  readonly id?: string;
  readonly kind?: TerminalKind;
  readonly scriptMode?: ScriptMode;
  readonly name?: string;
  readonly command?: string;
  readonly cwd?: string;
  readonly cols?: number;
  readonly rows?: number;
}

export type TerminalManagerEvent = TerminalOutputEvent | TerminalStatusEvent;

const DEFAULT_COLS = 80;
const DEFAULT_ROWS = 24;
const MAX_SCROLLBACK_CHARS = 250_000;

const require = createRequire(import.meta.url);

interface NodePtyModule {
  spawn: (
    file: string,
    args: string[],
    options: {
      name?: string;
      cols?: number;
      rows?: number;
      cwd?: string;
      env?: Record<string, string>;
    }
  ) => PtyProcess;
}

const defaultShell = (): {
  readonly command: string;
  readonly args: readonly string[];
  readonly name: string;
} => {
  if (process.platform === "win32") {
    const comspec = process.env["COMSPEC"] || "powershell.exe";
    return { args: [], command: comspec, name: path.basename(comspec) };
  }
  const shell = process.env["SHELL"] || "/bin/sh";
  return { args: ["-l"], command: shell, name: path.basename(shell) };
};

const commandShell = (
  command: string
): {
  readonly command: string;
  readonly args: readonly string[];
} => {
  if (process.platform === "win32") {
    return {
      args: ["/c", command],
      command: process.env["COMSPEC"] || "cmd.exe",
    };
  }
  return { args: ["-c", command], command: "sh" };
};

const clampDimension = (value: number | undefined, fallback: number): number => {
  if (value === undefined || !Number.isFinite(value)) {
    return fallback;
  }
  return Math.max(1, Math.min(500, Math.floor(value)));
};

const sanitizeEnv = (): Record<string, string> => {
  const env: Record<string, string> = {};
  for (const [key, val] of Object.entries(process.env)) {
    if (val !== undefined) {
      env[key] = val;
    }
  }
  env["TERM"] = "xterm-256color";
  env["COLORTERM"] = "truecolor";
  return env;
};

export const nodePtySpawner: PtySpawner = (options) => {
  let mod: NodePtyModule;
  try {
    mod = require("node-pty") as NodePtyModule;
  } catch (error) {
    throw new TerminalError({
      code: "pty_unavailable",
      message: `node-pty is unavailable: ${error instanceof Error ? error.message : String(error)}`,
    });
  }
  return mod.spawn(options.command, [...options.args], {
    cols: options.cols,
    cwd: options.cwd,
    env: options.env,
    name: "xterm-256color",
    rows: options.rows,
  });
};

interface ManagedTerminal {
  readonly id: string;
  readonly workspaceId: string;
  readonly kind: TerminalKind;
  readonly scriptMode?: ScriptMode;
  readonly name: string;
  readonly command?: string;
  readonly cwd: string;
  cols: number;
  rows: number;
  status: TerminalStatus;
  exitCode?: number;
  scrollback: string;
  readonly createdAt: number;
  pty: PtyProcess | null;
  disposeData?: () => void;
  disposeExit?: () => void;
}

const toDto = (term: ManagedTerminal): TerminalSessionDto => ({
  cols: term.cols,
  ...(term.command !== undefined ? { command: term.command } : {}),
  createdAt: term.createdAt,
  cwd: term.cwd,
  ...(term.exitCode !== undefined ? { exitCode: term.exitCode } : {}),
  id: term.id,
  kind: term.kind,
  name: term.name,
  rows: term.rows,
  ...(term.scriptMode !== undefined ? { scriptMode: term.scriptMode } : {}),
  scrollback: term.scrollback,
  status: term.status,
  workspaceId: term.workspaceId,
});

export class TerminalManager extends Context.Service<
  TerminalManager,
  {
    readonly listTerminals: (
      workspaceId: string
    ) => Effect.Effect<WorkspaceTerminalsDto, TerminalError | HistoryError>;
    readonly openTerminal: (
      input: OpenTerminalInput
    ) => Effect.Effect<TerminalSessionDto, TerminalError | HistoryError>;
    readonly writeInput: (
      terminalId: string,
      data: string
    ) => Effect.Effect<void, TerminalError>;
    readonly resize: (
      terminalId: string,
      cols: number,
      rows: number
    ) => Effect.Effect<void, TerminalError>;
    readonly killTerminal: (
      terminalId: string
    ) => Effect.Effect<void, TerminalError>;
    readonly killWorkspace: (workspaceId: string) => Effect.Effect<void>;
    readonly killAll: () => Effect.Effect<void>;
    readonly onEvent: (
      listener: (event: TerminalManagerEvent) => void
    ) => () => void;
  }
>()("@sakti/TerminalManager") {
  static readonly layer = (options?: {
    readonly spawner?: PtySpawner;
  }): Layer.Layer<TerminalManager, never, HistoryStore | Scope.Scope> =>
    Layer.effect(
      TerminalManager,
      Effect.gen(function* () {
        const historyStore = yield* HistoryStore;
        const scope = yield* Scope.Scope;
        const spawner = options?.spawner ?? nodePtySpawner;

        const terminals = new Map<string, ManagedTerminal>();
        const listeners = new Set<(event: TerminalManagerEvent) => void>();

        const emit = (event: TerminalManagerEvent): void => {
          for (const listener of listeners) {
            listener(event);
          }
        };

        const cleanupProcess = (term: ManagedTerminal): void => {
          term.disposeData?.();
          term.disposeExit?.();
          term.disposeData = undefined;
          term.disposeExit = undefined;
          if (term.pty !== null) {
            try {
              term.pty.kill();
            } catch {
              // Process already exited.
            }
            term.pty = null;
          }
        };

        yield* Scope.addFinalizer(
          scope,
          Effect.sync(() => {
            for (const term of terminals.values()) {
              cleanupProcess(term);
            }
            terminals.clear();
          })
        );

        const listTerminals = (
          workspaceId: string
        ): Effect.Effect<WorkspaceTerminalsDto, TerminalError | HistoryError> =>
          Effect.gen(function* () {
            const location =
              yield* historyStore.getWorkspaceLocation(workspaceId);
            if (location === null) {
              return yield* new TerminalError({
                code: "unknown_workspace",
                message: `Unknown workspace: ${workspaceId}`,
              });
            }
            const items: TerminalSessionDto[] = [];
            for (const term of terminals.values()) {
              if (term.workspaceId === workspaceId) {
                items.push(toDto(term));
              }
            }
            items.sort((a, b) => a.createdAt - b.createdAt);
            return { terminals: items, workspaceId };
          });

        const openTerminal = (
          input: OpenTerminalInput
        ): Effect.Effect<TerminalSessionDto, TerminalError | HistoryError> =>
          Effect.gen(function* () {
            const location = yield* historyStore.getWorkspaceLocation(
              input.workspaceId
            );
            if (location === null) {
              return yield* new TerminalError({
                code: "unknown_workspace",
                message: `Unknown workspace: ${input.workspaceId}`,
              });
            }

            if (input.id !== undefined) {
              const existing = terminals.get(input.id);
              if (existing !== undefined && existing.status === "running") {
                return toDto(existing);
              }
              if (existing !== undefined) {
                cleanupProcess(existing);
                terminals.delete(input.id);
              }
            }

            const kind: TerminalKind = input.kind ?? "shell";
            const shellSpec = defaultShell();
            const launch =
              input.command !== undefined
                ? commandShell(input.command)
                : { args: shellSpec.args, command: shellSpec.command };
            const cols = clampDimension(input.cols, DEFAULT_COLS);
            const rows = clampDimension(input.rows, DEFAULT_ROWS);
            const id = input.id ?? `term-${randomUUID()}`;
            const name = input.name?.trim() || shellSpec.name;
            const targetCwd = input.cwd ?? location.cwd;

            let pty: PtyProcess;
            try {
              pty = spawner({
                args: launch.args,
                command: launch.command,
                cols,
                cwd: targetCwd,
                env: sanitizeEnv(),
                rows,
              });
            } catch (error) {
              if (error instanceof TerminalError) {
                return yield* error;
              }
              return yield* new TerminalError({
                code: "pty_spawn_failed",
                message:
                  error instanceof Error ? error.message : String(error),
              });
            }

            const managed: ManagedTerminal = {
              cols,
              ...(input.command !== undefined ? { command: input.command } : {}),
              createdAt: Date.now(),
              cwd: targetCwd,
              id,
              kind,
              name,
              pty,
              rows,
              ...(input.scriptMode !== undefined
                ? { scriptMode: input.scriptMode }
                : {}),
              scrollback: "",
              status: "running",
              workspaceId: input.workspaceId,
            };

            const dataSub = pty.onData((data) => {
              const merged = managed.scrollback + data;
              managed.scrollback =
                merged.length > MAX_SCROLLBACK_CHARS
                  ? merged.slice(-MAX_SCROLLBACK_CHARS)
                  : merged;
              emit({
                data,
                terminalId: managed.id,
                type: "terminal.output",
                workspaceId: managed.workspaceId,
              });
            });
            managed.disposeData = () => dataSub.dispose();

            const exitSub = pty.onExit(({ exitCode }) => {
              managed.status = "exited";
              managed.exitCode = exitCode;
              managed.pty = null;
              managed.disposeData?.();
              managed.disposeExit?.();
              managed.disposeData = undefined;
              managed.disposeExit = undefined;
              emit({
                exitCode,
                status: "exited",
                terminalId: managed.id,
                type: "terminal.status",
                workspaceId: managed.workspaceId,
              });
            });
            managed.disposeExit = () => exitSub.dispose();

            terminals.set(id, managed);
            emit({
              status: "running",
              terminalId: managed.id,
              type: "terminal.status",
              workspaceId: managed.workspaceId,
            });
            return toDto(managed);
          });

        const writeInput = (
          terminalId: string,
          data: string
        ): Effect.Effect<void, TerminalError> =>
          Effect.gen(function* () {
            const term = terminals.get(terminalId);
            if (term === undefined) {
              return yield* new TerminalError({
                code: "unknown_terminal",
                message: `Unknown terminal: ${terminalId}`,
              });
            }
            if (term.pty === null || term.status !== "running") {
              return yield* new TerminalError({
                code: "terminal_not_running",
                message: `Terminal is not running: ${terminalId}`,
              });
            }
            term.pty.write(data);
          });

        const resize = (
          terminalId: string,
          cols: number,
          rows: number
        ): Effect.Effect<void, TerminalError> =>
          Effect.gen(function* () {
            const term = terminals.get(terminalId);
            if (term === undefined) {
              return yield* new TerminalError({
                code: "unknown_terminal",
                message: `Unknown terminal: ${terminalId}`,
              });
            }
            const nextCols = clampDimension(cols, term.cols);
            const nextRows = clampDimension(rows, term.rows);
            term.cols = nextCols;
            term.rows = nextRows;
            if (term.pty !== null && term.status === "running") {
              term.pty.resize(nextCols, nextRows);
            }
          });

        const killTerminal = (
          terminalId: string
        ): Effect.Effect<void, TerminalError> =>
          Effect.gen(function* () {
            const term = terminals.get(terminalId);
            if (term === undefined) {
              return yield* new TerminalError({
                code: "unknown_terminal",
                message: `Unknown terminal: ${terminalId}`,
              });
            }
            cleanupProcess(term);
            terminals.delete(terminalId);
            emit({
              deleted: true,
              ...(term.exitCode !== undefined ? { exitCode: term.exitCode } : {}),
              status: "exited",
              terminalId,
              type: "terminal.status",
              workspaceId: term.workspaceId,
            });
          });

        const killWorkspace = (workspaceId: string): Effect.Effect<void> =>
          Effect.sync(() => {
            for (const [id, term] of terminals.entries()) {
              if (term.workspaceId === workspaceId) {
                cleanupProcess(term);
                terminals.delete(id);
                emit({
                  deleted: true,
                  ...(term.exitCode !== undefined
                    ? { exitCode: term.exitCode }
                    : {}),
                  status: "exited",
                  terminalId: id,
                  type: "terminal.status",
                  workspaceId,
                });
              }
            }
          });

        const killAll = (): Effect.Effect<void> =>
          Effect.sync(() => {
            for (const term of terminals.values()) {
              cleanupProcess(term);
            }
            terminals.clear();
          });

        const onEvent = (
          listener: (event: TerminalManagerEvent) => void
        ): (() => void) => {
          listeners.add(listener);
          return () => {
            listeners.delete(listener);
          };
        };

        return TerminalManager.of({
          killAll,
          killTerminal,
          killWorkspace,
          listTerminals,
          onEvent,
          openTerminal,
          resize,
          writeInput,
        });
      })
    );
}
