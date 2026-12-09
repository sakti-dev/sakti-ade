import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { DatabaseSync } from "node:sqlite";

import { describe, expect, it } from "vite-plus/test";

import { openDb } from "../../db/db.ts";
import type { OpenedDb } from "../../db/db.ts";
import { LifecycleConflictError } from "../lifecycle-transition.ts";
import { OrchestrationStore } from "../orchestration-store.ts";
import type { ClaimRefused, LaunchClaim } from "../orchestration-store.ts";

interface TestDb {
  readonly opened: OpenedDb;
  readonly store: OrchestrationStore;
}

/** Opens a throwaway history DB and closes it after the test body runs. */
const withDb = (fn: (db: TestDb) => void): void => {
  const dir = fs.mkdtempSync(
    path.join(os.tmpdir(), "sakti-orchestration-claim-")
  );
  const opened = openDb(path.join(dir, "history.db"));
  try {
    fn({ opened, store: new OrchestrationStore(opened) });
  } finally {
    opened.sqlite.close();
    fs.rmSync(dir, { force: true, recursive: true });
  }
};

/** Seeds the project + Mission a run hangs off (FK targets). */
const seedMission = (sqlite: DatabaseSync): string => {
  sqlite
    .prepare("INSERT INTO projects (id, name, root_path) VALUES (?, ?, ?)")
    .run("p1", "Sakti", "/repo");
  sqlite
    .prepare(
      "INSERT INTO workspaces (id, project_id, kind, name) VALUES (?, ?, 'mission', ?)"
    )
    .run("ws-mission", "p1", "Mission");
  return "ws-mission";
};

/** The worker workspace the claim records; the FK requires it to exist first. */
const workerWorkspaceIdFor = (taskKey: string): string =>
  `ws-worker-${taskKey}`;

const seedWorkerWorkspace = (sqlite: DatabaseSync, taskKey: string): string => {
  const id = workerWorkspaceIdFor(taskKey);
  sqlite
    .prepare(
      "INSERT INTO workspaces (id, project_id, kind, name, parent_workspace_id) VALUES (?, 'p1', 'worker', ?, 'ws-mission')"
    )
    .run(id, `Worker ${taskKey}`);
  return id;
};

interface SeededRun {
  readonly runId: string;
  readonly taskIdFor: (key: string) => string;
}

/** Creates a run over `keys` (the first is a root, the rest follow `edges`). */
const seedRun = (
  store: OrchestrationStore,
  sqlite: DatabaseSync,
  input: {
    readonly keys: readonly string[];
    readonly edges?: readonly {
      readonly fromKey: string;
      readonly toKey: string;
    }[];
    readonly maxConcurrent?: number;
  }
): SeededRun => {
  const missionWorkspaceId = seedMission(sqlite);
  const { run, taskIds } = store.createRunWithGraph({
    edges: input.edges,
    maxConcurrent: input.maxConcurrent ?? 4,
    missionWorkspaceId,
    mode: "dag",
    tasks: input.keys.map((key) => ({
      description: `${key} works`,
      key,
      role: "worker" as const,
      title: key,
    })),
  });
  for (const key of input.keys) {
    seedWorkerWorkspace(sqlite, key);
  }
  return {
    runId: run.id,
    taskIdFor: (key) => {
      const taskId = taskIds.get(key);
      if (taskId === undefined) {
        throw new Error(`no task ${key} in the seeded run`);
      }
      return taskId;
    },
  };
};

const claim = (
  store: OrchestrationStore,
  runId: string,
  taskId: string,
  taskKey: string
): LaunchClaim | ClaimRefused =>
  store.claimTaskForLaunch({
    branch: `mission/worker-${taskKey}`,
    runId,
    taskId,
    workerWorkspaceId: workerWorkspaceIdFor(taskKey),
    worktreePath: `/tmp/worktrees/worker-${taskKey}`,
  });

const expectClaimed = (outcome: LaunchClaim | ClaimRefused): LaunchClaim => {
  if ("refused" in outcome) {
    throw new Error(`expected a claim, got refusal: ${outcome.refused}`);
  }
  return outcome;
};

const expectRefused = (outcome: LaunchClaim | ClaimRefused): ClaimRefused => {
  if (!("refused" in outcome)) {
    throw new Error("expected the claim to be refused");
  }
  return outcome;
};

const statusOf = (
  store: OrchestrationStore,
  runId: string,
  taskId: string
): string => {
  const task = store
    .getRunSnapshot(runId)
    ?.tasks.find((candidate) => candidate.id === taskId);
  if (task === undefined) {
    throw new Error(`task ${taskId} vanished from its run`);
  }
  return task.status;
};

describe("OrchestrationStore.claimTaskForLaunch", () => {
  it("claims a ready task, stamps the epoch and flips the task to running", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      store.stampRuntimeEpoch("epoch-1");

      const claim_ = expectClaimed(claim(store, runId, taskId, "api"));

      expect(claim_.attempt.status).toBe("starting");
      expect(claim_.attempt.attemptNumber).toBe(1);
      expect(claim_.attempt.runtimeEpoch).toBe("epoch-1");
      expect(claim_.attempt.heartbeatAt).toBeNull();
      expect(claim_.attempt.updatedAt === null).toBe(false);
      expect(claim_.attempt.taskId).toBe(taskId);
      expect(statusOf(store, runId, taskId)).toBe("running");
    });
  });

  it("refuses a second claim and names the live attempt", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      const first = expectClaimed(claim(store, runId, taskId, "api"));

      const second = expectRefused(claim(store, runId, taskId, "api"));

      expect(second).toEqual({
        refused: "task_has_live_attempt",
        liveAttemptId: first.attempt.id,
      });
      expect(store.liveAttemptForTask(taskId)?.id).toBe(first.attempt.id);
    });
  });

  it("refuses when every concurrency slot is taken", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api", "ui"],
        maxConcurrent: 1,
      });
      expectClaimed(claim(store, runId, taskIdFor("api"), "api"));

      const second = expectRefused(claim(store, runId, taskIdFor("ui"), "ui"));

      expect(second).toEqual({
        maxConcurrent: 1,
        refused: "capacity",
        running: 1,
      });
      expect(statusOf(store, runId, taskIdFor("ui"))).toBe("ready");
    });
  });

  it("refuses tasks that are not ready", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        edges: [{ fromKey: "api", toKey: "docs" }],
        keys: ["api", "docs"],
      });
      // `docs` waits on `api`, so the store created it `pending`.
      const pendingId = taskIdFor("docs");
      expect(expectRefused(claim(store, runId, pendingId, "docs"))).toEqual({
        refused: "task_not_ready",
      });

      const statuses = ["failed", "completed"] as const;
      for (const status of statuses) {
        opened.sqlite
          .prepare("UPDATE orchestration_tasks SET status = ? WHERE id = ?")
          .run(status, pendingId);
        expect(expectRefused(claim(store, runId, pendingId, "docs"))).toEqual({
          refused: "task_not_ready",
        });
      }
    });
  });

  it("claims a second task while capacity remains, numbering each attempt in its own claim", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api", "ui"],
        maxConcurrent: 2,
      });

      const api = expectClaimed(claim(store, runId, taskIdFor("api"), "api"));
      const ui = expectClaimed(claim(store, runId, taskIdFor("ui"), "ui"));

      expect(api.attempt.attemptNumber).toBe(1);
      expect(ui.attempt.attemptNumber).toBe(1);
      expect(statusOf(store, runId, taskIdFor("api"))).toBe("running");
      expect(statusOf(store, runId, taskIdFor("ui"))).toBe("running");
      expect(store.countRunningAttempts(runId)).toBe(2);
    });
  });

  it("refuses a task whose row left ready before the claim", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      // A sibling scheduler won the row between this scheduler's snapshot and its claim.
      opened.sqlite
        .prepare(
          "UPDATE orchestration_tasks SET status = 'running' WHERE id = ?"
        )
        .run(taskId);

      expect(expectRefused(claim(store, runId, taskId, "api"))).toEqual({
        refused: "task_not_ready",
      });
      expect(store.getRunSnapshot(runId)?.attempts).toHaveLength(0);
    });
  });

  it("refuses a claim when the run is no longer schedulable", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      opened.sqlite
        .prepare(
          "UPDATE orchestration_runs SET status = 'completed' WHERE id = ?"
        )
        .run(runId);

      expect(
        expectRefused(claim(store, runId, taskIdFor("api"), "api"))
      ).toEqual({
        refused: "run_not_schedulable",
      });
    });
  });
});

/** The attempt row as stored, for assertions a snapshot does not expose. */
const attemptRow = (sqlite: DatabaseSync, attemptId: string) =>
  sqlite
    .prepare("SELECT * FROM orchestration_attempts WHERE id = ?")
    .get(attemptId) as Record<string, unknown> | undefined;

const taskRow = (sqlite: DatabaseSync, taskId: string) =>
  sqlite
    .prepare("SELECT * FROM orchestration_tasks WHERE id = ?")
    .get(taskId) as Record<string, unknown> | undefined;

/**
 * Inserts a second live attempt for a task the way a pre-guard database could
 * carry one: the partial unique index is dropped first so the duplicate is
 * representable, because the store's "is this the last live attempt?" read
 * must stay honest even when the index is absent.
 */
const seedSurplusLiveAttempt = (
  sqlite: DatabaseSync,
  input: { readonly taskId: string; readonly workerWorkspaceId: string }
): string => {
  sqlite.exec("DROP INDEX IF EXISTS orchestration_attempts_one_live_idx");
  const id = "attempt-surplus";
  sqlite
    .prepare(
      `INSERT INTO orchestration_attempts
         (id, task_id, attempt_number, worker_workspace_id, branch, worktree_path, status, liveness, started_at, updated_at)
       VALUES (?, ?, 2, ?, 'mission/surplus', '/tmp/worktrees/surplus', 'starting', 'live', ?, ?)`
    )
    .run(
      id,
      input.taskId,
      input.workerWorkspaceId,
      "2026-01-01T00:00:00.000Z",
      "2026-01-01T00:00:00.000Z"
    );
  return id;
};

describe("OrchestrationStore.recordAttemptFailure", () => {
  it("leaves the task running when a surplus attempt dies beside a live one", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      const live = expectClaimed(claim(store, runId, taskId, "api"));
      const surplusId = seedSurplusLiveAttempt(opened.sqlite, {
        taskId,
        workerWorkspaceId: live.attempt.workerWorkspaceId,
      });

      const outcome = store.recordAttemptFailure({
        attemptId: surplusId,
        failedStage: "execution",
        lastError: "duplicate launch died",
      });

      expect(outcome.attempt.status).toBe("failed");
      expect(outcome.circuitBroken).toBe(false);
      expect(statusOf(store, runId, taskId)).toBe("running");
      expect(taskRow(opened.sqlite, taskId)?.failure_count).toBe(0);
      expect(attemptRow(opened.sqlite, live.attempt.id)?.status).toBe(
        "starting"
      );
      expect(outcome.task.status).toBe("running");
    });
  });

  it("reopens the task for the only live attempt, then trips the breaker", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      const first = expectClaimed(claim(store, runId, taskId, "api"));

      const one = store.recordAttemptFailure({
        attemptId: first.attempt.id,
        failedStage: "execution",
        lastError: "boom",
      });

      expect(one.circuitBroken).toBe(false);
      expect(one.alreadySettled).not.toBe(true);
      expect(one.attempt.status).toBe("failed");
      expect(one.task.status).toBe("ready");
      expect(one.task.failureCount).toBe(1);
      expect(statusOf(store, runId, taskId)).toBe("ready");

      const second = expectClaimed(claim(store, runId, taskId, "api"));
      const two = store.recordAttemptFailure({
        attemptId: second.attempt.id,
        failedStage: "execution",
        lastError: "boom again",
      });

      expect(two.circuitBroken).toBe(true);
      expect(two.attempt.status).toBe("circuit_broken");
      expect(two.task.status).toBe("failed");
      expect(two.task.failureCount).toBe(2);
      expect(statusOf(store, runId, taskId)).toBe("failed");
    });
  });

  it("never reopens a task that already completed or moved to integrating", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      const claimed = expectClaimed(claim(store, runId, taskId, "api"));

      const lateStatuses = ["completed", "integrating"] as const;
      for (const status of lateStatuses) {
        opened.sqlite
          .prepare("UPDATE orchestration_tasks SET status = ? WHERE id = ?")
          .run(status, taskId);
        opened.sqlite
          .prepare(
            "UPDATE orchestration_attempts SET status = 'running' WHERE id = ?"
          )
          .run(claimed.attempt.id);

        const outcome = store.recordAttemptFailure({
          attemptId: claimed.attempt.id,
          failedStage: "execution",
          lastError: "late failure",
        });

        expect(outcome.attempt.status).toBe("failed");
        expect(statusOf(store, runId, taskId)).toBe(status);
        expect(taskRow(opened.sqlite, taskId)?.failure_count).toBe(0);
      }
    });
  });

  it("re-settles an already terminal attempt without writing again", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      const claimed = expectClaimed(claim(store, runId, taskId, "api"));
      store.recordAttemptFailure({
        attemptId: claimed.attempt.id,
        failedStage: "execution",
        lastError: "first death",
      });

      const again = store.recordAttemptFailure({
        attemptId: claimed.attempt.id,
        failedStage: "integration",
        lastError: "second death",
      });

      expect(again.attempt.lastError).toBe("first death");
      expect(again.attempt.failedStage).toBe("execution");
      expect(again.task.failureCount).toBe(1);
      expect(again.task.status).toBe("ready");
      // Callers skip their escalation on this flag: a settlement that lost the
      // race must not wake the Leader a second time for the same attempt.
      expect(again.alreadySettled).toBe(true);
      expect(statusOf(store, runId, taskId)).toBe("ready");
    });
  });
});

describe("OrchestrationStore.markAttemptDispatched", () => {
  it("moves a starting attempt to running and names why a refusal happened", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      const claimed = expectClaimed(claim(store, runId, taskId, "api"));

      expect(store.markAttemptDispatched(claimed.attempt.id)).toEqual({
        applied: true,
      });
      const running = attemptRow(opened.sqlite, claimed.attempt.id);
      expect(running?.status).toBe("running");
      expect(running?.heartbeat_at).toBeNull();
      // A second dispatch of the same attempt is an idempotent self-edge (the
      // hub marks every worker turn, including steers), and it stays
      // distinguishable from an attempt that was settled underneath the caller.
      expect(store.markAttemptDispatched(claimed.attempt.id)).toEqual({
        applied: true,
      });

      store.recordAttemptFailure({
        attemptId: claimed.attempt.id,
        failedStage: "execution",
        lastError: "boom",
      });
      expect(store.markAttemptDispatched(claimed.attempt.id)).toEqual({
        reason: "settled",
      });
      expect(attemptRow(opened.sqlite, claimed.attempt.id)?.status).toBe(
        "failed"
      );
    });
  });

  it("resumes a parked attempt and its task when the queued reply's turn lands", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      const claimed = expectClaimed(claim(store, runId, taskId, "api"));
      parkAttempt(opened.sqlite, claimed.attempt.id, taskId);

      expect(store.markAttemptDispatched(claimed.attempt.id)).toEqual({
        applied: true,
      });
      expect(attemptRow(opened.sqlite, claimed.attempt.id)?.status).toBe(
        "running"
      );
      expect(statusOf(store, runId, taskId)).toBe("running");
    });
  });
});

/** Parks a claimed attempt and its task the way `message_leader` does. */
const parkAttempt = (
  sqlite: DatabaseSync,
  attemptId: string,
  taskId: string
): void => {
  sqlite
    .prepare("UPDATE orchestration_attempts SET status = 'parked' WHERE id = ?")
    .run(attemptId);
  sqlite
    .prepare("UPDATE orchestration_tasks SET status = 'parked' WHERE id = ?")
    .run(taskId);
};

describe("OrchestrationStore parked attempts", () => {
  it("counts a parked attempt as live, so a second claim is refused", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      const claimed = expectClaimed(claim(store, runId, taskId, "api"));
      parkAttempt(opened.sqlite, claimed.attempt.id, taskId);

      // A parked worker is waiting on a reply, not gone: its harness is still
      // attached, so nothing may claim the task a second time.
      expect(store.liveAttemptForTask(taskId)?.id).toBe(claimed.attempt.id);
      expect(expectRefused(claim(store, runId, taskId, "api"))).toMatchObject({
        liveAttemptId: claimed.attempt.id,
        refused: "task_has_live_attempt",
      });
    });
  });

  it("keeps a parked attempt out of the capacity count", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      const claimed = expectClaimed(claim(store, runId, taskId, "api"));
      parkAttempt(opened.sqlite, claimed.attempt.id, taskId);

      // A parked worker waits on the Leader; it does not hold a launch slot.
      expect(store.countRunningAttempts(runId)).toBe(0);
    });
  });

  it("rejects a second live attempt while one is parked", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      const claimed = expectClaimed(claim(store, runId, taskId, "api"));
      parkAttempt(opened.sqlite, claimed.attempt.id, taskId);

      expect(() =>
        opened.sqlite
          .prepare(
            `INSERT INTO orchestration_attempts
               (id, task_id, attempt_number, worker_workspace_id, branch, worktree_path, status)
             VALUES (?, ?, ?, ?, 'b2', '/tmp/other', 'starting')`
          )
          .run("dup", taskId, 2, workerWorkspaceIdFor("api"))
      ).toThrow(/UNIQUE/u);
    });
  });
});

describe("OrchestrationStore.completeTaskAndPromote", () => {
  it("refuses a second completion for an attempt that already settled", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      const claimed = expectClaimed(claim(store, runId, taskId, "api"));
      store.markAttemptDispatched(claimed.attempt.id);
      store.completeTaskAndPromote({
        attemptId: claimed.attempt.id,
        summary: "done",
        taskId,
      });

      const artifactsAfterFirst = store.getRunSnapshot(runId)?.artifacts.length;

      expect(() =>
        store.completeTaskAndPromote({
          attemptId: claimed.attempt.id,
          summary: "done again",
          taskId,
        })
      ).toThrow(LifecycleConflictError);
      expect(store.getRunSnapshot(runId)?.artifacts).toHaveLength(
        artifactsAfterFirst ?? 0
      );
    });
  });

  it("refuses to complete a task whose attempt already failed", () => {
    withDb(({ opened, store }) => {
      const { runId, taskIdFor } = seedRun(store, opened.sqlite, {
        keys: ["api"],
      });
      const taskId = taskIdFor("api");
      const claimed = expectClaimed(claim(store, runId, taskId, "api"));
      store.recordAttemptFailure({
        attemptId: claimed.attempt.id,
        failedStage: "execution",
        lastError: "boom",
      });

      expect(() =>
        store.completeTaskAndPromote({
          attemptId: claimed.attempt.id,
          summary: "done",
          taskId,
        })
      ).toThrow(LifecycleConflictError);
      expect(store.getRunSnapshot(runId)?.artifacts).toHaveLength(0);
      expect(statusOf(store, runId, taskId)).toBe("ready");
    });
  });
});

describe("OrchestrationStore runtime epoch", () => {
  it("round-trips the stamped epoch with last write winning", () => {
    withDb(({ store }) => {
      expect(store.currentRuntimeEpoch()).toBeNull();

      store.stampRuntimeEpoch("epoch-1");
      expect(store.currentRuntimeEpoch()).toBe("epoch-1");

      store.stampRuntimeEpoch("epoch-2");
      expect(store.currentRuntimeEpoch()).toBe("epoch-2");
    });
  });
});
