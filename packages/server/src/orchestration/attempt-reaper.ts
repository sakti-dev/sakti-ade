import { logFor } from "../logging/logger.ts";
import { WORKTREE_SETUP_TIMEOUT_MS } from "../worktree/worktree-setup.ts";
import type { OrchestrationAttemptRow } from "./orchestration-store.ts";
import { parseIsoMs } from "./timestamps.ts";

/**
 * Allowance for seeding a worker's `codedb` index from the Mission's, which
 * runs inside the `starting` window and is not covered by the worktree-setup
 * timeout: a cold index build is a legitimate multi-minute step.
 */
export const CODEDB_SEED_ALLOWANCE_MS = 600_000;

/**
 * A `starting` attempt is still creating its worktree, seeding codedb and
 * running worktree setup, so its deadline is the sum of those steps' allowances
 * plus slack for the surrounding git work — not just the setup timeout, which
 * would reap an attempt that is merely seeding. A `running` attempt has no
 * single long step, so an absence of activity for this long means the worker
 * died without reporting.
 */
export const STARTING_ATTEMPT_DEADLINE_MS =
  WORKTREE_SETUP_TIMEOUT_MS + CODEDB_SEED_ALLOWANCE_MS + 120_000;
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

/**
 * One reaped attempt, with everything the scheduler needs to clean up after it.
 * The reap settles the attempt; acting on that settlement (stopping the harness,
 * releasing its workspace, telling the Leader, rescheduling) is the scheduler's
 * job, so the reaper reports facts instead of performing them.
 */
export interface ReapedAttempt {
  readonly attemptId: string;
  readonly attemptNumber: number;
  readonly taskId: string;
  readonly workerWorkspaceId: string;
  readonly idleMs: number;
  /** The settlement tripped the circuit breaker for a task with no retries left. */
  readonly circuitBroken: boolean;
  /** Another path settled this attempt first, so this reap is a no-op. */
  readonly alreadySettled: boolean;
}

export interface ReapOutcome {
  readonly reaped: readonly ReapedAttempt[];
}

/** Last evidence that a worker was alive, ranked from most to least recent. */
const lastActivityMs = (attempt: OrchestrationAttemptRow): number =>
  parseIsoMs(attempt.heartbeatAt ?? attempt.updatedAt ?? attempt.startedAt);

/** Narrows the store's settlement outcome without depending on its exact type. */
const settlementFlags = (
  outcome: unknown
): { readonly alreadySettled: boolean; readonly circuitBroken: boolean } => {
  if (typeof outcome !== "object" || outcome === null) {
    return { alreadySettled: false, circuitBroken: false };
  }
  const { alreadySettled, circuitBroken } = outcome as {
    readonly alreadySettled?: unknown;
    readonly circuitBroken?: unknown;
  };
  return {
    alreadySettled: alreadySettled === true,
    circuitBroken: circuitBroken === true,
  };
};

/**
 * Settles live attempts whose worker has gone silent past its deadline, so a
 * crashed or hung worker never holds a task's only attempt slot forever.
 *
 * Settlement goes through `store.recordAttemptFailure`, which is idempotent per
 * attempt and only reopens the task when that attempt was its last live one.
 * Worktrees are left in place: the orphaned-worktree sweeper owns their removal.
 *
 * One attempt's settlement failure never stops the pass — the next tick retries
 * it, and the other stale attempts must still be reaped this tick.
 */
export const reapStaleAttempts = (
  store: ReapableStore,
  now: () => number = Date.now
): ReapOutcome => {
  const reaped: ReapedAttempt[] = [];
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
    let outcome: unknown;
    try {
      outcome = store.recordAttemptFailure({
        attemptId: attempt.id,
        failedStage: "execution",
        lastError: `reaped: no worker activity for ${Math.round(idleMs / 1000)}s`,
      });
    } catch (error) {
      logFor("attempt-reaper").info({
        event: "settle.failed",
        attemptId: attempt.id,
        error: String(error),
      });
      continue;
    }
    reaped.push({
      ...settlementFlags(outcome),
      attemptId: attempt.id,
      attemptNumber: attempt.attemptNumber,
      idleMs,
      taskId: attempt.taskId,
      workerWorkspaceId: attempt.workerWorkspaceId,
    });
  }
  return { reaped };
};
