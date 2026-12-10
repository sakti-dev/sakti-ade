import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { DatabaseSync } from "node:sqlite";

import { describe, expect, it } from "vite-plus/test";

import { openDb, type OpenedDb } from "../../db/db.ts";
import type { TaskTodoItemDto } from "../../protocol.ts";
import { LifecycleConflictError } from "../lifecycle-transition.ts";
import {
  COMPLETABLE_ATTEMPT_STATUSES,
  contractFilesOf,
  LIVE_ATTEMPT_STATUSES,
  OrchestrationStore,
  RUNNING_ATTEMPT_STATUSES,
  SCHEDULABLE_RUN_STATUSES,
  SETTLEABLE_ATTEMPT_STATUSES,
  todosOfTask,
} from "../orchestration-store.ts";

/** The seven Phase 2 tables migration 14 must create. */
const ORCHESTRATION_TABLES = [
  "orchestration_artifacts",
  "orchestration_attempts",
  "orchestration_messages",
  "orchestration_mutation_receipts",
  "orchestration_runs",
  "orchestration_task_edges",
  "orchestration_tasks",
] as const;

interface TestDb {
  readonly opened: OpenedDb;
  readonly store: OrchestrationStore;
}

/** Opens a throwaway history DB and closes it after the test body runs. */
const withDb = (fn: (db: TestDb) => void): void => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-orchestration-"));
  const opened = openDb(path.join(dir, "history.db"));
  try {
    fn({ opened, store: new OrchestrationStore(opened) });
  } finally {
    opened.sqlite.close();
    fs.rmSync(dir, { force: true, recursive: true });
  }
};

const tableNames = (sqlite: DatabaseSync): readonly string[] =>
  (
    sqlite
      .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
      .all() as unknown[]
  ).map((row) => (row as { name: string }).name);

const columnNames = (sqlite: DatabaseSync, table: string): readonly string[] =>
  (sqlite.prepare(`PRAGMA table_info(${table})`).all() as unknown[]).map(
    (row) => (row as { name: string }).name
  );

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

const seedWorkerWorkspace = (sqlite: DatabaseSync, taskKey: string): string => {
  const id = `ws-worker-${taskKey}`;
  sqlite
    .prepare(
      "INSERT INTO workspaces (id, project_id, kind, name, parent_workspace_id) VALUES (?, 'p1', 'worker', ?, 'ws-mission')"
    )
    .run(id, `Worker ${taskKey}`);
  return id;
};

const taskStatuses = (store: OrchestrationStore, runId: string) =>
  new Map(
    store.getRunSnapshot(runId)?.tasks.map((task) => [task.key, task.status])
  );

describe("migration 14", () => {
  it("creates the orchestration tables and the workspace columns", () => {
    withDb(({ opened }) => {
      expect(tableNames(opened.sqlite)).toEqual(
        expect.arrayContaining([...ORCHESTRATION_TABLES])
      );
      expect(columnNames(opened.sqlite, "workspaces")).toEqual(
        expect.arrayContaining([
          "kind",
          "parent_workspace_id",
          "orchestration_task_id",
        ])
      );
      expect(columnNames(opened.sqlite, "orchestration_task_edges")).toEqual(
        expect.arrayContaining(["run_id", "from_task_id", "to_task_id", "kind"])
      );
      expect(
        columnNames(opened.sqlite, "orchestration_mutation_receipts")
      ).toEqual(
        expect.arrayContaining([
          "scope_id",
          "request_id",
          "command_type",
          "result_json",
        ])
      );
    });
  });

  it("accepts worker workspaces and keeps foreign keys enforced", () => {
    withDb(({ opened }) => {
      const { sqlite } = opened;
      expect(
        (
          sqlite.prepare("PRAGMA foreign_keys").get() as {
            foreign_keys: number;
          }
        ).foreign_keys
      ).toBe(1);
      seedMission(sqlite);
      const workerId = seedWorkerWorkspace(sqlite, "a");
      expect(
        (
          sqlite
            .prepare(
              "SELECT kind, parent_workspace_id FROM workspaces WHERE id = ?"
            )
            .get(workerId) as { kind: string; parent_workspace_id: string }
        ).kind
      ).toBe("worker");
      // Deleting the parent Mission must cascade onto its worker workspaces.
      sqlite.prepare("DELETE FROM workspaces WHERE id = 'ws-mission'").run();
      expect(
        (
          sqlite.prepare("SELECT COUNT(*) AS total FROM workspaces").get() as {
            total: number;
          }
        ).total
      ).toBe(0);
    });
  });

  it("rebuilds workspaces without dropping dependent history rows", () => {
    const dir = fs.mkdtempSync(
      path.join(os.tmpdir(), "sakti-orchestration-rebuild-")
    );
    const dbPath = path.join(dir, "history.db");
    try {
      const first = openDb(dbPath);
      // Rewind to the pre-rebuild schema the way an upgrading install would
      // look: the round column still under its old `review_round` name and
      // migrations 14 and 18 pending.
      first.sqlite
        .prepare(
          "ALTER TABLE workspaces RENAME COLUMN verify_round TO review_round"
        )
        .run();
      first.sqlite
        .prepare("DELETE FROM _migrations WHERE id IN (14, 18)")
        .run();
      first.sqlite
        .prepare(
          "INSERT INTO projects (id, name, root_path) VALUES ('p1', 'Sakti', '/repo')"
        )
        .run();
      first.sqlite
        .prepare(
          `INSERT INTO workspaces
             (id, project_id, kind, name, branch, worktree_path, phase, workflow, goal,
              review_round, overrides_profile, next_seq)
           VALUES ('ws-mission', 'p1', 'mission', 'Mission', 'mission/x', '/repo/x', 'build',
              'hotfix', 'ship it', 2, 1, 7)`
        )
        .run();
      first.sqlite
        .prepare(
          "INSERT INTO turns (id, workspace_id, seq, user_text) VALUES ('t1', 'ws-mission', 1, 'hi')"
        )
        .run();
      first.sqlite.close();

      const second = openDb(dbPath);
      try {
        const row = second.sqlite
          .prepare("SELECT * FROM workspaces WHERE id = 'ws-mission'")
          .get() as Record<string, unknown>;
        expect(row.kind).toBe("mission");
        expect(row.branch).toBe("mission/x");
        expect(row.worktree_path).toBe("/repo/x");
        expect(row.phase).toBe("build");
        expect(row.workflow).toBe("hotfix");
        expect(row.goal).toBe("ship it");
        expect(row.verify_round).toBe(2);
        expect(row.overrides_profile).toBe(1);
        expect(row.next_seq).toBe(7);
        expect(row.parent_workspace_id).toBeNull();
        expect(row.orchestration_task_id).toBeNull();
        expect(
          (
            second.sqlite
              .prepare(
                "SELECT COUNT(*) AS total FROM turns WHERE workspace_id = 'ws-mission'"
              )
              .get() as { total: number }
          ).total
        ).toBe(1);
        expect(
          (
            second.sqlite.prepare("PRAGMA foreign_keys").get() as {
              foreign_keys: number;
            }
          ).foreign_keys
        ).toBe(1);
      } finally {
        second.sqlite.close();
      }
    } finally {
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});

describe("migration 15", () => {
  it("adds the nullable contract freeze columns to orchestration_runs", () => {
    withDb(({ opened }) => {
      expect(columnNames(opened.sqlite, "orchestration_runs")).toEqual(
        expect.arrayContaining(["contract_summary", "contract_files_json"])
      );
      const nullable = (
        opened.sqlite
          .prepare("PRAGMA table_info(orchestration_runs)")
          .all() as {
          name: string;
          notnull: number;
        }[]
      ).filter((column) => column.name.startsWith("contract_"));
      expect(nullable).toHaveLength(2);
      for (const column of nullable) {
        expect(column.notnull).toBe(0);
      }
    });
  });
});

describe("migration 16", () => {
  it("adds the todos_json column with an empty-list default", () => {
    withDb(({ opened }) => {
      const columns = opened.sqlite
        .prepare("PRAGMA table_info(orchestration_tasks)")
        .all() as {
        dflt_value: string | null;
        name: string;
        notnull: number;
      }[];
      const todos = columns.find((column) => column.name === "todos_json");
      expect(todos).toBeDefined();
      expect(todos?.notnull).toBe(1);
      expect(todos?.dflt_value).toBe("'[]'");
    });
  });
});

describe("OrchestrationStore task todos", () => {
  it("seeds every authored Todo as pending and keeps them in order", () => {
    withDb(({ opened, store }) => {
      const missionWorkspaceId = seedMission(opened.sqlite);
      const { run } = store.createRunWithGraph({
        missionWorkspaceId,
        mode: "dag",
        tasks: [
          {
            description: "Build the API",
            key: "api",
            role: "worker",
            title: "API",
            todos: ["  read the schema  ", "", "write the handler"],
          },
          {
            description: "Build the UI",
            key: "ui",
            role: "worker",
            title: "UI",
          },
        ],
      });

      const tasks = store.getRunSnapshot(run.id)?.tasks ?? [];
      const api = tasks.find((task) => task.key === "api");
      expect(api === undefined ? [] : todosOfTask(api)).toStrictEqual([
        { content: "read the schema", status: "pending" },
        { content: "write the handler", status: "pending" },
      ]);
      const ui = tasks.find((task) => task.key === "ui");
      expect(ui === undefined ? null : todosOfTask(ui)).toStrictEqual([]);
      expect(ui?.todosJson).toBe("[]");
    });
  });

  it("replaces the checklist and reads it back after a reopen", () => {
    withDb(({ opened, store }) => {
      const missionWorkspaceId = seedMission(opened.sqlite);
      const { run, taskIds } = store.createRunWithGraph({
        missionWorkspaceId,
        mode: "dag",
        tasks: [
          {
            description: "Build the API",
            key: "api",
            role: "worker",
            title: "API",
            todos: ["read the schema"],
          },
        ],
      });
      const taskId = taskIds.get("api") ?? "";
      const next: readonly TaskTodoItemDto[] = [
        { content: "read the schema", status: "completed" },
        { content: "write the handler", status: "in_progress" },
      ];

      expect(store.updateTaskTodos(taskId, next)).toStrictEqual(next);
      const stored = store.getRunSnapshot(run.id)?.tasks[0];
      if (stored === undefined) {
        throw new Error("the api task vanished from its run");
      }
      expect(todosOfTask(stored)).toStrictEqual(next);
      // The mutation bumps updated_at so the Orchestrator can order refreshes.
      expect(stored.updatedAt >= stored.createdAt).toBe(true);

      // Garbage in the column reads as an empty checklist, never a throw.
      opened.sqlite
        .prepare("UPDATE orchestration_tasks SET todos_json = ? WHERE id = ?")
        .run("{not json", taskId);
      const corrupted = store.getRunSnapshot(run.id)?.tasks[0];
      expect(
        corrupted === undefined ? null : todosOfTask(corrupted)
      ).toStrictEqual([]);
    });
  });
});

describe("OrchestrationStore.createRunWithGraph", () => {
  it("starts root tasks ready and dependent tasks pending", () => {
    withDb(({ opened, store }) => {
      const missionWorkspaceId = seedMission(opened.sqlite);
      const { run, taskIds } = store.createRunWithGraph({
        baseCommitSha: "abc123",
        edges: [
          { fromKey: "contract", toKey: "api" },
          { fromKey: "contract", toKey: "ui" },
        ],
        missionWorkspaceId,
        mode: "dag",
        tasks: [
          {
            description: "Freeze the contract",
            key: "contract",
            role: "contract",
            title: "Contract",
          },
          {
            description: "Build the API",
            key: "api",
            ownedPaths: ["src/api"],
            role: "worker",
            title: "API",
          },
          {
            description: "Build the UI",
            key: "ui",
            role: "worker",
            title: "UI",
          },
        ],
      });

      expect(run.status).toBe("running");
      expect(run.maxConcurrent).toBe(4);
      expect(run.maxDepth).toBe(2);
      expect(taskIds.size).toBe(3);
      const statuses = taskStatuses(store, run.id);
      expect(statuses.size).toBe(3);
      expect(statuses.get("contract")).toBe("ready");
      expect(statuses.get("api")).toBe("pending");
      expect(statuses.get("ui")).toBe("pending");

      const ready = store.listReadyTasks(run.id);
      expect(ready.map((task) => task.key)).toEqual(["contract"]);
      expect(JSON.parse(ready[0]?.ownedPathsJson ?? "[]")).toEqual([]);
      expect(store.getActiveRun(missionWorkspaceId)?.id).toBe(run.id);
    });
  });

  it("rejects edges that reference keys outside the graph", () => {
    withDb(({ opened, store }) => {
      const missionWorkspaceId = seedMission(opened.sqlite);
      expect(() =>
        store.createRunWithGraph({
          edges: [{ fromKey: "missing", toKey: "api" }],
          missionWorkspaceId,
          mode: "dag",
          tasks: [
            { description: "Build", key: "api", role: "worker", title: "API" },
          ],
        })
      ).toThrow(/outside this run's graph/u);
    });
  });

  it("persists the contract freeze summary and files of a run", () => {
    withDb(({ opened, store }) => {
      const missionWorkspaceId = seedMission(opened.sqlite);
      const { run } = store.createRunWithGraph({
        contractFiles: ["src/db/schema.ts", "src/protocol.ts"],
        contractSummary: "Froze the task DTOs and the orchestration schema.",
        missionWorkspaceId,
        mode: "max",
        tasks: [
          { description: "Build", key: "api", role: "worker", title: "API" },
        ],
      });

      const snapshot = store.getRunSnapshot(run.id);
      expect(snapshot?.run.contractSummary).toBe(
        "Froze the task DTOs and the orchestration schema."
      );
      expect(contractFilesOf(snapshot?.run ?? run)).toStrictEqual([
        "src/db/schema.ts",
        "src/protocol.ts",
      ]);
      expect(
        (
          opened.sqlite
            .prepare(
              "SELECT contract_files_json FROM orchestration_runs WHERE id = ?"
            )
            .get(run.id) as { contract_files_json: string }
        ).contract_files_json
      ).toBe('["src/db/schema.ts","src/protocol.ts"]');

      // A run created without a Contract Freeze stores nulls, not empty strings.
      const plain = store.createRunWithGraph({
        missionWorkspaceId,
        mode: "dag",
        tasks: [
          { description: "Build", key: "api", role: "worker", title: "API" },
        ],
      });
      const plainRun = store.getRunSnapshot(plain.run.id)?.run;
      expect(plainRun?.contractSummary).toBeNull();
      expect(plainRun?.contractFilesJson).toBeNull();
      expect(contractFilesOf(plainRun ?? plain.run)).toStrictEqual([]);
    });
  });
});

describe("OrchestrationStore.completeTaskAndPromote", () => {
  it("promotes a diamond join only after every upstream task completes", () => {
    withDb(({ opened, store }) => {
      const missionWorkspaceId = seedMission(opened.sqlite);
      const { run, taskIds } = store.createRunWithGraph({
        edges: [
          { fromKey: "left", toKey: "join" },
          { fromKey: "right", toKey: "join" },
        ],
        missionWorkspaceId,
        mode: "dag",
        tasks: [
          { description: "Left", key: "left", role: "worker", title: "Left" },
          {
            description: "Right",
            key: "right",
            role: "worker",
            title: "Right",
          },
          { description: "Join", key: "join", role: "wire", title: "Join" },
        ],
      });

      const complete = (key: string) => {
        const taskId = taskIds.get(key);
        if (taskId === undefined) {
          throw new Error(`unknown task ${key}`);
        }
        const attempt = store.recordAttemptStart({
          branch: `mission/${key}`,
          taskId,
          workerWorkspaceId: seedWorkerWorkspace(opened.sqlite, key),
          worktreePath: `/repo/.worktrees/${key}`,
        });
        return store.completeTaskAndPromote({
          attemptId: attempt.id,
          changedFiles: [`src/${key}.ts`],
          commitSha: `sha-${key}`,
          summary: `${key} done`,
          taskId,
        });
      };

      expect(complete("left").promotedTaskIds).toEqual([]);
      expect(taskStatuses(store, run.id).get("join")).toBe("pending");

      const promoted = complete("right");
      expect(promoted.promotedTaskIds).toEqual([taskIds.get("join")]);
      expect(taskStatuses(store, run.id).get("join")).toBe("ready");

      const snapshot = store.getRunSnapshot(run.id);
      expect(snapshot?.artifacts).toHaveLength(2);
      expect(snapshot?.run.status).toBe("running");
      complete("join");
      expect(store.getRunSnapshot(run.id)?.run.status).toBe("completed");
      expect(store.pendingReviewRuns()).toEqual([run.id]);
      expect(snapshot?.artifacts[0]?.changedFilesJson).toBe('["src/left.ts"]');
      expect(snapshot?.tasks.find((task) => task.key === "join")?.status).toBe(
        "ready"
      );
      expect(store.countRunningAttempts(run.id)).toBe(0);
    });
  });
});

describe("OrchestrationStore.recordAttemptFailure", () => {
  it("circles back to ready, then trips the circuit breaker after maxRetries", () => {
    withDb(({ opened, store }) => {
      const missionWorkspaceId = seedMission(opened.sqlite);
      const { run, taskIds } = store.createRunWithGraph({
        missionWorkspaceId,
        mode: "dag",
        tasks: [
          {
            description: "Flaky",
            key: "flaky",
            maxRetries: 2,
            role: "worker",
            title: "Flaky",
          },
        ],
      });
      const taskId = taskIds.get("flaky");
      if (taskId === undefined) {
        throw new Error("task was not created");
      }
      const workerWorkspaceId = seedWorkerWorkspace(opened.sqlite, "flaky");
      const start = () =>
        store.recordAttemptStart({
          branch: "mission/flaky",
          taskId,
          workerWorkspaceId,
          worktreePath: "/repo/.worktrees/flaky",
        });

      const firstAttempt = start();
      expect(store.countRunningAttempts(run.id)).toBe(1);
      const first = store.recordAttemptFailure({
        attemptId: firstAttempt.id,
        failedStage: "execution",
        lastError: "harness exited",
      });
      expect(first.circuitBroken).toBe(false);
      expect(first.attempt.status).toBe("failed");
      expect(first.task.status).toBe("ready");
      expect(first.task.failureCount).toBe(1);

      const second = store.recordAttemptFailure({
        attemptId: start().id,
        failedStage: "integration",
      });
      expect(second.circuitBroken).toBe(true);
      expect(second.attempt.status).toBe("circuit_broken");
      expect(second.attempt.failedStage).toBe("integration");
      expect(second.task.status).toBe("failed");
      expect(second.task.failureCount).toBe(2);
      expect(store.countRunningAttempts(run.id)).toBe(0);
    });
  });
});

describe("OrchestrationStore.withIdempotentReceipt", () => {
  it("replays the stored result instead of re-running the mutation", () => {
    withDb(({ store }) => {
      let calls = 0;
      const mutate = () => {
        calls += 1;
        return { accepted: true, sequence: calls };
      };
      const receipt = {
        commandType: "manage_task",
        requestId: "req-1",
        scopeId: "run-1",
      };

      const first = store.withIdempotentReceipt(receipt, mutate);
      const replay = store.withIdempotentReceipt(receipt, mutate);
      const otherRequest = store.withIdempotentReceipt(
        { ...receipt, requestId: "req-2" },
        mutate
      );

      expect(first).toEqual({ accepted: true, sequence: 1 });
      expect(replay).toEqual(first);
      expect(otherRequest).toEqual({ accepted: true, sequence: 2 });
      expect(calls).toBe(2);
    });
  });

  it("does not store a receipt when the mutation throws", () => {
    withDb(({ store }) => {
      const receipt = {
        commandType: "manage_task",
        requestId: "req-throw",
        scopeId: "run-1",
      };
      expect(() =>
        store.withIdempotentReceipt(receipt, () => {
          throw new Error("boom");
        })
      ).toThrow("boom");
      expect(store.withIdempotentReceipt(receipt, () => "retried")).toBe(
        "retried"
      );
    });
  });
});

describe("OrchestrationStore messages", () => {
  it("records pending messages and marks them delivered", () => {
    withDb(({ opened, store }) => {
      const missionWorkspaceId = seedMission(opened.sqlite);
      const { run, taskIds } = store.createRunWithGraph({
        missionWorkspaceId,
        mode: "dag",
        tasks: [
          { description: "Work", key: "work", role: "worker", title: "Work" },
        ],
      });
      const taskId = taskIds.get("work");
      if (taskId === undefined) {
        throw new Error("task was not created");
      }
      const question = store.recordMessage({
        body: "Which schema version?",
        kind: "question",
        runId: run.id,
        sender: "worker",
        taskId,
      });
      const steer = store.recordMessage({
        body: "Use migration 14",
        kind: "steer",
        metadataJson: '{"mode":"steer"}',
        runId: run.id,
        sender: "leader",
        taskId,
      });

      // Ordinary messages are born delivered: they reached their reader when
      // the row was written. Only a wake brief starts pending.
      expect(question.deliveryState).toBe("delivered");
      expect(
        store.getRunSnapshot(run.id)?.messages.map((row) => row.kind)
      ).toEqual(["question", "steer"]);
      expect(store.markMessagesDelivered([steer.id])).toBe(1);
      expect(store.markMessagesDelivered([])).toBe(0);
      expect(
        store
          .getRunSnapshot(run.id)
          ?.messages.find((row) => row.id === steer.id)?.deliveryState
      ).toBe("delivered");
    });
  });
});

const seedRunRow = (
  sqlite: DatabaseSync
): { runId: string; taskId: string } => {
  seedMission(sqlite);
  sqlite
    .prepare(
      "INSERT INTO orchestration_runs (id, mission_workspace_id, mode, status) VALUES ('r1', 'ws-mission', 'dag', 'running')"
    )
    .run();
  sqlite
    .prepare(
      `INSERT INTO orchestration_tasks (id, run_id, key, title, description, role, status)
       VALUES ('t1', 'r1', 'a', 'A', 'a', 'worker', 'running')`
    )
    .run();
  return { runId: "r1", taskId: "t1" };
};

describe("OrchestrationStore message delivery truth", () => {
  it("writes ordinary messages as already delivered", () => {
    withDb(({ opened, store }) => {
      const { runId, taskId } = seedRunRow(opened.sqlite);

      const message = store.recordMessage({
        body: "claimed attempt 1",
        kind: "progress",
        runId,
        sender: "leader",
        taskId,
      });

      expect(message.deliveryState).toBe("delivered");
    });
  });

  it("keeps a wake brief pending and attributes it to the system", () => {
    withDb(({ opened, store }) => {
      const { runId, taskId } = seedRunRow(opened.sqlite);

      const wake = store.recordPendingWake({
        body: "# Escalation",
        generation: 1,
        runId,
        taskId,
      });

      expect(wake.deliveryState).toBe("pending");
      // The brief is a system escalation; calling it `leader` made the Leader's
      // own view read its escalations back as its progress notes.
      expect(wake.sender).toBe("watchdog");
      expect(wake.metadataJson).toBe('{"wake":true}');
    });
  });

  it("closes a finished run's pending wakes", () => {
    withDb(({ opened, store }) => {
      const { runId, taskId } = seedRunRow(opened.sqlite);
      const wake = store.recordPendingWake({
        body: "# Escalation",
        generation: 1,
        runId,
        taskId,
      });

      expect(store.closePendingWakes(runId)).toBe(1);
      expect(store.markWakeDelivered(wake.id)).toBe(false);
      expect(store.listPendingWakes(runId)).toEqual([]);
    });
  });
});

const seedAttempt = (
  store: OrchestrationStore,
  sqlite: DatabaseSync,
  status = "running"
) => {
  const missionWorkspaceId = seedMission(sqlite);
  const { run, taskIds } = store.createRunWithGraph({
    missionWorkspaceId,
    mode: "dag",
    tasks: [
      { description: "Work", key: "work", role: "worker", title: "Work" },
    ],
  });
  const taskId = taskIds.get("work") ?? "";
  const attempt = store.recordAttemptStart({
    branch: "mission/work",
    runtimeEpoch: "old-epoch",
    taskId,
    workerWorkspaceId: seedWorkerWorkspace(sqlite, "work"),
    worktreePath: "/repo/.worktrees/work",
  });
  sqlite
    .prepare(
      "UPDATE orchestration_attempts SET status = ?, heartbeat_at = '2000-01-01T00:00:00.000Z' WHERE id = ?"
    )
    .run(status, attempt.id);
  sqlite
    .prepare("UPDATE orchestration_tasks SET status = ? WHERE id = ?")
    .run(status === "parked" ? "parked" : "running", taskId);
  return { attempt, run, taskId };
};

describe("OrchestrationStore interrupted lifecycle", () => {
  it("classifies interrupted as live and settleable, but not schedulable, running, or completable", () => {
    expect(SCHEDULABLE_RUN_STATUSES).not.toContain("interrupted");
    expect(LIVE_ATTEMPT_STATUSES).toContain("interrupted");
    expect(SETTLEABLE_ATTEMPT_STATUSES).toContain("interrupted");
    expect(RUNNING_ATTEMPT_STATUSES).not.toContain("interrupted");
    expect(COMPLETABLE_ATTEMPT_STATUSES).not.toContain("interrupted");
  });

  it("marks a running attempt interrupted without re-arming its task", () => {
    withDb(({ opened, store }) => {
      const { attempt, run, taskId } = seedAttempt(store, opened.sqlite);
      store.markAttemptInterrupted(attempt.id, "server restarted mid-work");
      expect(
        store
          .getRunSnapshot(run.id)
          ?.attempts.find((row) => row.id === attempt.id)
      ).toMatchObject({
        liveness: "unverifiable",
        lastError: "server restarted mid-work",
        status: "interrupted",
      });
      expect(store.liveAttemptForTask(taskId)?.status).toBe("interrupted");
      expect(store.listLiveAttempts()).toEqual([]);
      expect(store.listInterruptedAttempts(run.id)).toEqual([
        expect.objectContaining({ id: attempt.id, status: "interrupted" }),
      ]);
      expect(store.getRunSnapshot(run.id)?.tasks[0]?.status).toBe("running");
    });
  });

  it("parks only non-terminal runs and refuses terminal or already interrupted runs", () => {
    withDb(({ opened, store }) => {
      const { run } = seedAttempt(store, opened.sqlite);
      store.markRunInterrupted(run.id);
      expect(store.getRunSnapshot(run.id)?.run.status).toBe("interrupted");
      expect(() => store.markRunInterrupted(run.id)).toThrow(
        LifecycleConflictError
      );
      for (const status of ["completed", "failed", "cancelled"]) {
        const next = store.createRunWithGraph({
          missionWorkspaceId: "ws-mission",
          mode: "dag",
          tasks: [
            { description: "Next", key: "next", role: "worker", title: "Next" },
          ],
        });
        opened.sqlite
          .prepare("UPDATE orchestration_runs SET status = ? WHERE id = ?")
          .run(status, next.run.id);
        expect(() => store.markRunInterrupted(next.run.id)).toThrow(
          LifecycleConflictError
        );
      }
    });
  });

  it("revives the same attempt in place and refuses a second revival", () => {
    withDb(({ opened, store }) => {
      const { attempt, run, taskId } = seedAttempt(store, opened.sqlite);
      store.stampRuntimeEpoch("new-epoch");
      store.markAttemptInterrupted(attempt.id, "server restarted mid-work");
      const revived = store.reviveAttemptInPlace({
        attemptId: attempt.id,
        runtimeEpoch: "new-epoch",
        to: "running",
      });
      expect(revived.attempt).toMatchObject({
        heartbeatAt: expect.any(String),
        id: attempt.id,
        liveness: "live",
        revivalCount: 1,
        runtimeEpoch: "new-epoch",
        status: "running",
        workerWorkspaceId: attempt.workerWorkspaceId,
        worktreePath: attempt.worktreePath,
      });
      expect(revived.task.status).toBe("running");
      expect(store.countRunningAttempts(run.id)).toBe(1);
      expect(() =>
        store.reviveAttemptInPlace({
          attemptId: attempt.id,
          runtimeEpoch: "new-epoch",
          to: "running",
        })
      ).toThrow(LifecycleConflictError);
      expect(store.getRunSnapshot(run.id)?.tasks[0]?.id).toBe(taskId);
    });
  });

  it("revives a parked worker as parked without sending it a continuation turn", () => {
    withDb(({ opened, store }) => {
      const { attempt, run } = seedAttempt(store, opened.sqlite, "parked");
      store.markAttemptInterrupted(attempt.id, "parked: server restarted");
      const revived = store.reviveAttemptInPlace({
        attemptId: attempt.id,
        runtimeEpoch: "new-epoch",
        to: "parked",
      });
      expect(revived.attempt.status).toBe("parked");
      expect(revived.task.status).toBe("parked");
      expect(store.countRunningAttempts(run.id)).toBe(0);
    });
  });

  it("cancels interrupted attempts but rejects stale completions", () => {
    withDb(({ opened, store }) => {
      const { attempt, taskId } = seedAttempt(store, opened.sqlite);
      store.markAttemptInterrupted(attempt.id, "server restarted mid-work");
      expect(() =>
        store.completeTaskAndPromote({
          attemptId: attempt.id,
          changedFiles: [],
          commitSha: "sha",
          summary: "stale",
          taskId,
        })
      ).toThrow(LifecycleConflictError);
      const cancelled = store.settleAttemptCancelled({
        attemptId: attempt.id,
        lastError: "fallback",
      });
      expect(cancelled.attempt.status).toBe("cancelled");
      expect(cancelled.task.status).toBe("ready");
    });
  });
});
