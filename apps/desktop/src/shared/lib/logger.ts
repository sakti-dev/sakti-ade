export type LogLevel = "debug" | "info" | "warn" | "error";

export type LogDomain =
  | "ACP"
  | "CHAT"
  | "DB"
  | "INSPECTOR"
  | "SERVER"
  | "SETTINGS"
  | "TABS"
  | "UI"
  | "WORKSPACE"
  | "WS";

export type LogContext = Record<string, unknown> & {
  domain?: LogDomain;
  module?: string;
  scope?: string;
};

export interface Logger {
  child: (context: LogContext) => Logger;
  debug: (message: string, context?: LogContext) => void;
  info: (message: string, context?: LogContext) => void;
  warn: (message: string, context?: LogContext) => void;
  error: (message: string, error?: unknown, context?: LogContext) => void;
}

const LEVEL_RANK: Record<LogLevel, number> = {
  debug: 0,
  info: 1,
  warn: 2,
  error: 3,
};

const INTERNAL_CONTEXT_KEYS = new Set(["domain", "module", "scope"]);
const NEEDS_QUOTES_PATTERN = /[\s"=]/;

const getMinLevel = (): LogLevel => {
  if (typeof localStorage !== "undefined") {
    const stored = localStorage.getItem("sakti-code:log-level");
    if (stored === "debug" || stored === "info" || stored === "warn" || stored === "error") {
      return stored;
    }
  }
  return "info";
};

const formatValue = (value: unknown): string => {
  if (value === null || value === undefined) {
    return String(value);
  }
  const str = typeof value === "string" ? value : JSON.stringify(value);
  return NEEDS_QUOTES_PATTERN.test(str) ? JSON.stringify(str) : str;
};

const formatLine = (
  level: LogLevel,
  message: string,
  base: LogContext,
  extra?: LogContext,
  err?: unknown,
): string => {
  const merged: LogContext = { ...base, ...extra };
  const domain = merged.domain ?? "UI";
  const mod = merged.module ?? "app";
  const scope = merged.scope ? `:${merged.scope}` : "";

  const fields: string[] = [];
  for (const [key, val] of Object.entries(merged)) {
    if (!INTERNAL_CONTEXT_KEYS.has(key) && val !== undefined) {
      fields.push(`${key}=${formatValue(val)}`);
    }
  }
  if (err !== undefined) {
    const errMsg = err instanceof Error ? err.message : String(err);
    fields.push(`error=${formatValue(errMsg)}`);
  }

  const suffix = fields.length > 0 ? ` ${fields.join(" ")}` : "";
  return `[${level.toUpperCase()}] [${domain}/${mod}${scope}] ${message}${suffix}`;
};

export const createLogger = (baseContext: LogContext = {}): Logger => {
  const emit = (level: LogLevel, message: string, extra?: LogContext, err?: unknown): void => {
    if (LEVEL_RANK[level] < LEVEL_RANK[getMinLevel()]) {
      return;
    }
    const line = formatLine(level, message, baseContext, extra, err);
    if (level === "error") {
      console.error(line);
    } else if (level === "warn") {
      console.warn(line);
    } else if (level === "debug") {
      console.debug(line);
    } else {
      console.info(line);
    }
  };

  return {
    child: (context) => createLogger({ ...baseContext, ...context }),
    debug: (message, context) => emit("debug", message, context),
    info: (message, context) => emit("info", message, context),
    warn: (message, context) => emit("warn", message, context),
    error: (message, err, context) => emit("error", message, context, err),
  };
};
