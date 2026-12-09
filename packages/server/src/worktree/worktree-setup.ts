import { spawn } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

import { readWorktreeSetup } from "../scripts/scripts-config.ts";

/**
 * Per-worktree setup, mirroring T3 Code's `runOnWorktreeCreate` project
 * scripts: a fresh Mission or Worker worktree runs the project's own setup
 * command (`bun install`, …) instead of inheriting dependency caches by
 * symlink or copy. Detection order:
 *
 * 1. `"worktreeSetup"` in `.agents/sakti.json` (legacy:
 *    `.agents/scripts.json`);
 * 2. the first matching lockfile in the worktree root;
 * 3. nothing — the worktree starts cold and the agent installs by hand.
 *
 * Everything is best-effort: a failed or missing setup never blocks a
 * spawn; the result carries the exit code and an output tail for
 * diagnostics.
 */

/** Cap on one setup command; a wedged install must not stall a spawn forever. */
export const WORKTREE_SETUP_TIMEOUT_MS = 10 * 60 * 1000;
const TAIL_LINE_COUNT = 8;
const TAIL_LINE_MAX_LENGTH = 400;
/** Grace period after a timeout kill before resolving unconditionally. */
const KILL_GRACE_MS = 500;

export interface WorktreeSetupResult {
  /** false when no setup command was detected; the worktree starts cold. */
  readonly ran: boolean;
  readonly ok: boolean;
  readonly command: string | null;
  readonly exitCode: number | null;
  readonly tail: readonly string[];
}

export interface DetectedSetup {
  readonly command: string;
  /** Working directory relative to the worktree root. */
  readonly cwd: string;
}

const LOCKFILE_SETUPS = [
  { command: "bun install", file: "bun.lock" },
  { command: "bun install", file: "bun.lockb" },
  { command: "pnpm install --frozen-lockfile", file: "pnpm-lock.yaml" },
  { command: "npm ci", file: "package-lock.json" },
  { command: "yarn install --immutable", file: "yarn.lock" },
] as const;

export const detectSetupCommand = (worktreePath: string): DetectedSetup | null => {
  const configured = readWorktreeSetup(worktreePath);
  if (configured !== null) {
    return { command: configured.command, cwd: configured.cwd ?? "." };
  }
  for (const { command, file } of LOCKFILE_SETUPS) {
    if (fs.existsSync(path.join(worktreePath, file))) {
      return { command, cwd: "." };
    }
  }
  return null;
};

const clampTailLine = (line: string): string =>
  line.length > TAIL_LINE_MAX_LENGTH
    ? `${line.slice(0, TAIL_LINE_MAX_LENGTH - 1)}…`
    : line;

export interface WorktreeSetupOptions {
  /** Replaces the real spawn; resolves with the exit code and captured tail. */
  readonly runCommand?: (
    command: string,
    cwd: string,
    timeoutMs: number,
  ) => Promise<{ exitCode: number | null; tail: string[] }>;
  readonly timeoutMs?: number;
}

const runCommandDefault = (
  command: string,
  cwd: string,
  timeoutMs: number,
): Promise<{ exitCode: number | null; tail: string[] }> =>
  new Promise((resolve) => {
    const child =
      process.platform === "win32"
        ? spawn("cmd", ["/c", command], {
            cwd,
            detached: false,
            stdio: ["ignore", "pipe", "pipe"],
          })
        : spawn("sh", ["-c", command], {
            cwd,
            // Detached so the child leads its own process group: a setup
            // command forks grandchildren that inherit the stdio pipes, and
            // killing only the direct child would orphan them — `close` would
            // never fire and this promise would never resolve.
            detached: true,
            stdio: ["ignore", "pipe", "pipe"],
          });
    const tail: string[] = [];
    const pushLine = (line: string): void => {
      tail.push(clampTailLine(line));
      if (tail.length > TAIL_LINE_COUNT) {
        tail.shift();
      }
    };
    const pushTail = (chunk: Buffer): void => {
      for (const line of chunk.toString("utf8").split(/\r?\n/u)) {
        if (line.length === 0) {
          continue;
        }
        pushLine(line);
      }
    };
    child.stdout.on("data", pushTail);
    child.stderr.on("data", pushTail);
    // Exactly one resolution wins: `close` (normal/error exit) or the
    // post-kill grace timer when the pipes are still held by a grandchild.
    let resolved = false;
    const resolveOnce = (exitCode: number | null): void => {
      if (!resolved) {
        resolved = true;
        resolve({ exitCode, tail });
      }
    };
    let timer: ReturnType<typeof setTimeout> | undefined;
    const clearTimer = (): void => {
      if (timer !== undefined) {
        clearTimeout(timer);
        timer = undefined;
      }
    };
    timer = setTimeout(() => {
      // Kill the whole process group (POSIX), falling back to the direct
      // child on win32 or when the group is already gone.
      try {
        if (child.pid !== undefined) {
          process.kill(-child.pid, "SIGKILL");
        }
      } catch {
        child.kill("SIGKILL");
      }
      pushLine(`setup timed out after ${timeoutMs}ms`);
      // Grace period: if grandchildren still hold the pipes, `close` never
      // fires — resolve anyway so the spawn can never stall forever.
      timer = setTimeout(() => resolveOnce(null), KILL_GRACE_MS);
    }, timeoutMs);
    child.on("error", (error) => {
      clearTimer();
      pushLine(`setup failed to start: ${error.message}`);
      resolveOnce(null);
    });
    child.on("close", (code) => {
      clearTimer();
      resolveOnce(code);
    });
  });

const setupFailedResult = (
  command: string | null,
  error: unknown,
): WorktreeSetupResult => ({
  command,
  exitCode: null,
  ok: false,
  ran: true,
  tail: [
    `setup failed: ${error instanceof Error ? error.message : String(error)}`,
  ],
});

export const runWorktreeSetup = async (
  worktreePath: string,
  options: WorktreeSetupOptions = {},
): Promise<WorktreeSetupResult> => {
  const run = options.runCommand ?? runCommandDefault;
  const timeoutMs = options.timeoutMs ?? WORKTREE_SETUP_TIMEOUT_MS;
  try {
    const detected = detectSetupCommand(worktreePath);
    if (detected === null) {
      return { command: null, exitCode: null, ok: true, ran: false, tail: [] };
    }
    try {
      const { exitCode, tail } = await run(
        detected.command,
        path.join(worktreePath, detected.cwd),
        timeoutMs,
      );
      return {
        command: detected.command,
        exitCode,
        ok: exitCode === 0,
        ran: true,
        tail,
      };
    } catch (error) {
      return setupFailedResult(detected.command, error);
    }
  } catch (error) {
    // Detection itself failed (unthrowable today, but the never-throw
    // contract holds by construction, not by luck).
    return setupFailedResult(null, error);
  }
};
