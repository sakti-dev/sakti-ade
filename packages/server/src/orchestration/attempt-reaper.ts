import { WORKTREE_SETUP_TIMEOUT_MS } from "../worktree/worktree-setup.ts";
import type { OrchestrationAttemptRow } from "./orchestration-store.ts";

/**
 * A `starting` attempt is still creating its worktree, seeding codedb and
 * running worktree setup, so its deadline is the setup timeout plus slack for
 * the surrounding git work. A `running` attempt has no single long step, so an
 * absence of activity for this long means the worker died without reporting.
 */
export const STARTING_ATTEMPT_DEADLINE_MS = WORKTREE_SETUP_TIMEOUT_MS + 120_000;
export const RUNNING_ATTEMPT_DEADLINE_MS = 30 * 60 * 1000;

/** The slice of the store the reaper needs; keeps it testable with a fake. */
export interface ReapableStore {
  readonly listLiveAttempts: () => OrchestrationAttemptRow[];
  readonly recordAttemptFailure: (input: {
    readonly attemptId: string;
    readonly failedStage: "execution";
    readonly lastError: string;
  }) => unknown;
}

export interface ReapOutcome {
  readonly reaped: readonly string[];
}

/** Last evidence that a worker was alive, ranked from most to least recent. */
const lastActivityMs = (attempt: OrchestrationAttemptRow): number =>
  Date.parse(attempt.heartbeatAt ?? attempt.updatedAt ?? attempt.startedAt);

/**
 * Settles live attempts whose worker has gone silent past its deadline, so a
 * crashed or hung worker never holds a task's only attempt slot forever.
 *
 * Settlement goes through `store.recordAttemptFailure`, which is idempotent per
 * attempt and only reopens the task when that attempt was its last live one.
 * Worktrees are left in place: the orphaned-worktree sweeper owns their removal.
 */
export const reapStaleAttempts = (
  store: ReapableStore,
  now: () => number = Date.now,
): ReapOutcome => {
  const reaped: string[] = [];
  for (const attempt of store.listLiveAttempts()) {
    if (attempt.status !== "starting" && attempt.status !== "running") {
      continue;
    }
    const deadlineMs =
      attempt.status === "starting"
        ? STARTING_ATTEMPT_DEADLINE_MS
        : RUNNING_ATTEMPT_DEADLINE_MS;
    const idleMs = now() - lastActivityMs(attempt);
    if (idleMs < deadlineMs) {
      continue;
    }
    store.recordAttemptFailure({
      attemptId: attempt.id,
      failedStage: "execution",
      lastError: `reaped: no worker activity for ${Math.round(idleMs / 1000)}s`,
    });
    reaped.push(attempt.id);
  }
  return { reaped };
};
