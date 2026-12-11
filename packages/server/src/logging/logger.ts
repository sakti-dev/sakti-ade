import fs from "node:fs";

import { pino } from "pino";

/**
 * Structured logging for the server process: one JSON object per line
 * (NDJSON), written synchronously so a crash never loses the tail that
 * diagnoses it.
 *
 * Every subsystem logs through a scoped child (`logFor("chat-hub")`) whose
 * lines carry `scope`, `event`, and the payload fields at the top level, so a
 * log file is jq-queryable:
 *
 *     jq -c 'select(.event == "leader.wake")' .logs/server-current.ndjson
 *
 * Until `initLogger` runs (the Electron runtime wires the per-boot file in),
 * children fall back to the legacy human format on `console` — unit tests spy
 * on that shape, and nothing is lost when no file is wired.
 */

interface LogPayload {
  readonly event?: string;
  readonly [field: string]: unknown;
}

interface LogFileInput {
  /** Absolute path of this boot's NDJSON log file. */
  readonly filePath: string;
  /** Minimum level; defaults to `SAKTI_LOG_LEVEL` then `info`. */
  readonly level?: string | undefined;
}

let root: pino.Logger | null = null;
const children = new Map<string, pino.Logger>();

/** Legacy human format: `[scope] event {"payload"...}` on stdout/console. */
const consoleFallback = (scope: string): pino.Logger => {
  const emit =
    (level: "info" | "warn" | "error") =>
    (payload: LogPayload, msg?: string): void => {
      const { event, ...rest } = payload;
      const headline = `[${scope}] ${event ?? msg ?? ""}`;
      // The legacy channel for `info` is `console.log`, matching the historical
      // call sites (and their test spies).
      const channel = level === "info" ? "log" : level;
      if (Object.keys(rest).length > 0) {
        console[channel](headline, rest);
      } else {
        console[channel](headline);
      }
    };
  return {
    child: (bindings: { readonly scope?: string }): pino.Logger =>
      consoleFallback(`${scope}:${String(bindings.scope ?? "")}`),
    debug: () => {},
    error: emit("error"),
    fatal: emit("error"),
    info: emit("info"),
    trace: () => {},
    warn: emit("warn"),
  } as unknown as pino.Logger;
};

/**
 * Binds the process logger to this boot's file. Called once by the runtime
 * before any subsystem logs; later calls re-bind and drop cached children.
 */
export const initLogger = (input: LogFileInput): void => {
  root = pino(
    {
      base: undefined,
      formatters: { level: (label) => ({ level: label }) },
      level: input.level ?? process.env["SAKTI_LOG_LEVEL"] ?? "info",
      timestamp: pino.stdTimeFunctions.isoTime,
    },
    pino.destination({ dest: input.filePath, mkdir: true, sync: true })
  );
  children.clear();
};

/**
 * The scoped logger for one subsystem. Children are cached per scope; before
 * `initLogger` they emit the legacy console format so tests and un-wired
 * contexts keep their existing output.
 */
export const logFor = (scope: string): pino.Logger => {
  const existing = children.get(scope);
  if (existing !== undefined) {
    return existing;
  }
  // The fallback already carries its scope; only a real root needs the child.
  const child = root === null ? consoleFallback(scope) : root.child({ scope });
  children.set(scope, child);
  return child;
};

/** Test seam: drop the bound file and all cached children. */
export const resetLogger = (): void => {
  root = null;
  children.clear();
};

/** Whether the process logger is bound to a file. */
export const isLoggerInitialized = (): boolean => root !== null;

/** Never let logging failures take the app down with them. */
export const safeWriteLogLine = (filePath: string, line: string): void => {
  try {
    fs.appendFileSync(filePath, line);
  } catch {
    // ignore logging errors
  }
};
