import fs from "node:fs";
import path from "node:path";

import { logFor } from "../logging/logger.ts";
import { runGit } from "../worktree/git.ts";
import { removeWorkerWorktree } from "./branch-integrator.ts";
import type { AttemptWorktreeRow } from "./orchestration-store.ts";

/**
 * Attempt statuses whose worktree is finished with. Anything else is either
 * live (`starting`/`running`) or waiting on a Leader reply (`parked`), and its
 * directory must survive the sweep.
 */
const SETTLED_ATTEMPT_STATUSES = new Set<AttemptWorktreeRow["status"]>([
  "completed",
  "failed",
  "circuit_broken",
  "cancelled",
]);

/**
 * An unrouted directory younger than this is left alone: a launch creates its
 * worktree before it records the attempt, and a sweep in that window would
 * delete work a live launch is about to use.
 */
export const ORPHAN_GRACE_MS = 10 * 60 * 1000;

/** The slice of the store the sweeper needs; keeps it testable with a fake. */
export interface SweepableStore {
  readonly listAttemptWorktrees: () => readonly AttemptWorktreeRow[];
  readonly markAttemptWorktreeReleased: (attemptId: string) => void;
}

export interface SweepInput {
  readonly store: SweepableStore;
  readonly projectRoot: string;
  readonly workersRoot: string;
  readonly now?: () => number;
}

export interface SweepOutcome {
  /** Directories this sweep removed. */
  readonly removed: readonly string[];
  /** Directories deliberately left in place (live work, or a failed removal). */
  readonly kept: readonly string[];
}

/** Worktree paths git reports for the project, normalized and deduplicated. */
const worktreePathsOnDisk = (projectRoot: string): readonly string[] => {
  const listed = runGit(projectRoot, ["worktree", "list", "--porcelain"]);
  if (!listed.ok) {
    logFor("worktree-sweeper").info({
      event: "list.failed",
      stderr: listed.stderr,
    });
    return [];
  }
  return [
    ...new Set(
      listed.stdout
        .split("\n")
        .filter((line) => line.startsWith("worktree "))
        .map((line) => path.resolve(line.slice("worktree ".length).trim()))
    ),
  ];
};

/** Worker worktree directories present under `workersRoot`, resolved. */
const workerDirectoriesOnDisk = (workersRoot: string): readonly string[] => {
  if (!fs.existsSync(workersRoot)) {
    return [];
  }
  return fs
    .readdirSync(workersRoot, { withFileTypes: true })
    .filter((entry) => entry.isDirectory())
    .map((entry) => path.resolve(workersRoot, entry.name));
};

/**
 * Removes one directory. A git-registered worktree goes through
 * `removeWorkerWorktree` (which prunes the index and drops the checkout); an
 * unrouted leftover is deleted straight off disk, since git has nothing to
 * unregister. The branch ref is always kept: a branch with no worktree is
 * harmless, a deleted one is not recoverable, and the attempt's commits are
 * already merged into the Mission branch.
 */
const removeDirectory = (input: {
  readonly projectRoot: string;
  readonly registered: boolean;
  readonly worktreePath: string;
}): { readonly ok: boolean; readonly message?: string } => {
  if (input.registered) {
    return removeWorkerWorktree({
      keepBranch: true,
      projectRoot: input.projectRoot,
      workerBranch: "",
      workerWorktreePath: input.worktreePath,
    });
  }
  try {
    fs.rmSync(input.worktreePath, { force: true, recursive: true });
  } catch (error) {
    return { message: String(error), ok: false };
  }
  runGit(input.projectRoot, ["worktree", "prune"]);
  return { ok: true };
};

/**
 * Removes worker worktrees nothing can still use: directories belonging to
 * settled attempts that were never released, and directories under the workers
 * root with no attempt row at all. Live and parked attempts are never touched,
 * and a removal failure is reported in `kept` rather than thrown — the next
 * sweep retries it.
 *
 * Synchronous and side-effecting only on git/disk, so the same call serves the
 * boot hook and the hourly sweep.
 */
export const sweepOrphanedWorktrees = (input: SweepInput): SweepOutcome => {
  const nowMs = (input.now ?? Date.now)();
  // Group by resolved path, not "last row wins": a conflict repair deliberately
  // reuses its predecessor's worktree, so one directory can carry a settled row
  // and a live one. Judging one arbitrary row would delete a directory a worker
  // is writing into.
  const attemptsByPath = new Map<string, AttemptWorktreeRow[]>();
  for (const attempt of input.store.listAttemptWorktrees()) {
    const key = path.resolve(attempt.worktreePath);
    const rows = attemptsByPath.get(key) ?? [];
    rows.push(attempt);
    attemptsByPath.set(key, rows);
  }
  const registeredPaths = new Set(worktreePathsOnDisk(input.projectRoot));
  const removed: string[] = [];
  const kept: string[] = [];

  const sweep = (
    worktreePath: string,
    attempts: readonly AttemptWorktreeRow[]
  ): void => {
    const removal = removeDirectory({
      projectRoot: input.projectRoot,
      registered: registeredPaths.has(worktreePath),
      worktreePath,
    });
    if (!removal.ok) {
      logFor("worktree-sweeper").info({
        event: "remove.failed",
        attemptIds: attempts.map((attempt) => attempt.id),
        message: removal.message ?? null,
        worktreePath,
      });
      kept.push(worktreePath);
      return;
    }
    // Every row on the path is marked released, so no still-open row keeps the
    // guard re-checking a directory that no longer exists.
    for (const attempt of attempts) {
      input.store.markAttemptWorktreeReleased(attempt.id);
    }
    removed.push(worktreePath);
  };

  for (const worktreePath of registeredPaths) {
    const attempts = attemptsByPath.get(worktreePath);
    // Not ours: the project root, the Mission worktree, another checkout.
    if (attempts === undefined) {
      continue;
    }
    // A path is removable only when *every* attempt sharing it settled and at
    // least one of them was never released.
    if (
      attempts.some((attempt) => !SETTLED_ATTEMPT_STATUSES.has(attempt.status))
    ) {
      kept.push(worktreePath);
      continue;
    }
    if (attempts.every((attempt) => attempt.worktreeReleased === 1)) {
      continue;
    }
    sweep(worktreePath, attempts);
  }

  for (const worktreePath of workerDirectoriesOnDisk(input.workersRoot)) {
    // Attempt rows are swept above, and a path git does not list is not a
    // worktree git can remove — an attempt's directory is handled once.
    if (attemptsByPath.has(worktreePath)) {
      continue;
    }
    let ageMs: number;
    try {
      ageMs = nowMs - fs.statSync(worktreePath).mtimeMs;
    } catch {
      // Vanished between listing and stat: nothing left to remove.
      continue;
    }
    if (ageMs < ORPHAN_GRACE_MS) {
      kept.push(worktreePath);
      continue;
    }
    sweep(worktreePath, []);
  }

  return { kept, removed };
};
