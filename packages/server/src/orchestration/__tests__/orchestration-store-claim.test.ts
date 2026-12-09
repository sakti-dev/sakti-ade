import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { DatabaseSync } from "node:sqlite";

import { describe, expect, it } from "vite-plus/test";

import { openDb } from "../../db/db.ts";
import type { OpenedDb } from "../../db/db.ts";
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
