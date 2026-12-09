import { DatabaseSync } from "node:sqlite";

import { describe, expect, it } from "vite-plus/test";

import {
  beginLifecycleWriteTransaction,
  commitLifecycleWriteTransaction,
  LEGAL_ATTEMPT_TRANSITIONS,
  LEGAL_TASK_TRANSITIONS,
  LifecycleConflictError,
  newRuntimeEpoch,
  rollbackLifecycleWriteTransaction,
  transitionAttempt,
  transitionTask,
} from "../lifecycle-transition.ts";

const makeSqlite = (): DatabaseSync => {
  const sqlite = new DatabaseSync(":memory:");
  sqlite.exec(
    "CREATE TABLE orchestration_tasks (id TEXT PRIMARY KEY, status TEXT NOT NULL, updated_at TEXT)"
  );
  sqlite.exec(
    "CREATE TABLE orchestration_attempts (id TEXT PRIMARY KEY, status TEXT NOT NULL, updated_at TEXT)"
  );
  return sqlite;
};

const statusOf = (
  sqlite: DatabaseSync,
  table: string,
  id: string
): string | undefined =>
  (
    sqlite.prepare(`SELECT status FROM ${table} WHERE id = ?`).get(id) as
      | { status: string }
      | undefined
  )?.status;

describe("guarded lifecycle transitions", () => {
  it("transitions a matching status and reports changed", () => {
    const sqlite = makeSqlite();
    sqlite
      .prepare(
        "INSERT INTO orchestration_tasks (id, status) VALUES ('t', 'ready')"
      )
      .run();

    expect(
      transitionTask(sqlite, { from: "ready", id: "t", to: "running" })
    ).toEqual({
      changed: true,
    });
    expect(statusOf(sqlite, "orchestration_tasks", "t")).toBe("running");
  });

  it("throws on an illegal edge and leaves the row alone", () => {
    const sqlite = makeSqlite();
    sqlite
      .prepare(
        "INSERT INTO orchestration_tasks (id, status) VALUES ('t', 'completed')"
      )
      .run();

    expect(() =>
      transitionTask(sqlite, { from: "completed", id: "t", to: "ready" })
    ).toThrow(LifecycleConflictError);
    expect(statusOf(sqlite, "orchestration_tasks", "t")).toBe("completed");
  });

  it("throws when the row changed under us (lost race)", () => {
    const sqlite = makeSqlite();
    sqlite
      .prepare(
        "INSERT INTO orchestration_tasks (id, status) VALUES ('t', 'ready')"
      )
      .run();
    sqlite
      .prepare(
        "UPDATE orchestration_tasks SET status = 'running' WHERE id = 't'"
      )
      .run();

    expect(() =>
      transitionTask(sqlite, { from: "ready", id: "t", to: "running" })
    ).toThrow(LifecycleConflictError);
    expect(statusOf(sqlite, "orchestration_tasks", "t")).toBe("running");
  });

  it("carries a lifecycle_conflict code the coordinator can pattern-match", () => {
    const sqlite = makeSqlite();
    sqlite
      .prepare(
        "INSERT INTO orchestration_tasks (id, status) VALUES ('t', 'pending')"
      )
      .run();

    try {
      transitionTask(sqlite, { from: "pending", id: "t", to: "completed" });
      expect.unreachable("pending cannot complete directly");
    } catch (error) {
      expect(error).toBeInstanceOf(LifecycleConflictError);
      expect((error as LifecycleConflictError).code).toBe("lifecycle_conflict");
    }
  });

  it("throws when the row does not exist", () => {
    const sqlite = makeSqlite();
    expect(() =>
      transitionTask(sqlite, { from: "ready", id: "nope", to: "running" })
    ).toThrow(/was not found/u);
  });

  it("accepts several expected from-states and writes projections", () => {
    const sqlite = makeSqlite();
    sqlite
      .prepare(
        "INSERT INTO orchestration_tasks (id, status) VALUES ('t', 'parked')"
      )
      .run();

    expect(
      transitionTask(sqlite, {
        from: ["running", "parked"],
        id: "t",
        projection: { updated_at: "2026-01-01T00:00:00.000Z" },
        to: "failed",
      })
    ).toEqual({ changed: true });

    expect(
      sqlite
        .prepare(
          "SELECT status, updated_at FROM orchestration_tasks WHERE id = 't'"
        )
        .get()
    ).toEqual({ status: "failed", updated_at: "2026-01-01T00:00:00.000Z" });
  });

  it("refuses a projection column name that is not a plain snake_case identifier", () => {
    const sqlite = makeSqlite();
    sqlite
      .prepare(
        "INSERT INTO orchestration_tasks (id, status) VALUES ('t', 'ready')"
      )
      .run();

    expect(() =>
      transitionTask(sqlite, {
        from: "ready",
        id: "t",
        projection: { "status = 'completed' --": 1 },
        to: "running",
      })
    ).toThrow(/Unsupported lifecycle projection column/u);
    expect(statusOf(sqlite, "orchestration_tasks", "t")).toBe("ready");
  });

  it("declares terminal states with no outgoing edges", () => {
    expect(LEGAL_TASK_TRANSITIONS.completed).toEqual(["completed"]);
    expect(LEGAL_TASK_TRANSITIONS.cancelled).toEqual(["cancelled"]);
    expect(LEGAL_ATTEMPT_TRANSITIONS.failed).toEqual(["failed"]);
    expect(LEGAL_ATTEMPT_TRANSITIONS.circuit_broken).toEqual([
      "circuit_broken",
    ]);
  });

  it("guards attempts the same way", () => {
    const sqlite = makeSqlite();
    sqlite
      .prepare(
        "INSERT INTO orchestration_attempts (id, status) VALUES ('a', 'failed')"
      )
      .run();

    expect(() =>
      transitionAttempt(sqlite, { from: "starting", id: "a", to: "running" })
    ).toThrow(LifecycleConflictError);

    sqlite
      .prepare(
        "INSERT INTO orchestration_attempts (id, status) VALUES ('b', 'starting')"
      )
      .run();
    expect(
      transitionAttempt(sqlite, { from: "starting", id: "b", to: "running" })
    ).toEqual({
      changed: true,
    });
    expect(statusOf(sqlite, "orchestration_attempts", "b")).toBe("running");
  });
});

describe("lifecycle write transactions", () => {
  it("commits a write transaction it opened", () => {
    const sqlite = makeSqlite();
    const transaction = beginLifecycleWriteTransaction(sqlite, "task_settle");
    sqlite
      .prepare(
        "INSERT INTO orchestration_tasks (id, status) VALUES ('t', 'ready')"
      )
      .run();
    commitLifecycleWriteTransaction(sqlite, transaction);

    expect(statusOf(sqlite, "orchestration_tasks", "t")).toBe("ready");
    expect(sqlite.isTransaction).toBe(false);
  });

  it("rolls back a write transaction it opened", () => {
    const sqlite = makeSqlite();
    const transaction = beginLifecycleWriteTransaction(sqlite, "task_settle");
    sqlite
      .prepare(
        "INSERT INTO orchestration_tasks (id, status) VALUES ('t', 'ready')"
      )
      .run();
    rollbackLifecycleWriteTransaction(sqlite, transaction);

    expect(statusOf(sqlite, "orchestration_tasks", "t")).toBeUndefined();
    expect(sqlite.isTransaction).toBe(false);
  });

  it("nests inside an open transaction and rolls back to its savepoint only", () => {
    const sqlite = makeSqlite();
    sqlite.exec("BEGIN IMMEDIATE");
    sqlite
      .prepare(
        "INSERT INTO orchestration_tasks (id, status) VALUES ('outer', 'ready')"
      )
      .run();
    const nested = beginLifecycleWriteTransaction(sqlite, "attempt_settle");
    sqlite
      .prepare(
        "INSERT INTO orchestration_tasks (id, status) VALUES ('inner', 'ready')"
      )
      .run();
    rollbackLifecycleWriteTransaction(sqlite, nested);
    sqlite.exec("COMMIT");

    expect(statusOf(sqlite, "orchestration_tasks", "outer")).toBe("ready");
    expect(statusOf(sqlite, "orchestration_tasks", "inner")).toBeUndefined();
  });

  it("ignores a rollback when SQLite already ended the transaction", () => {
    const sqlite = makeSqlite();
    rollbackLifecycleWriteTransaction(sqlite, { savepoint: null });
    expect(sqlite.isTransaction).toBe(false);
  });

  it("rejects a savepoint name that is not a plain identifier", () => {
    const sqlite = makeSqlite();
    expect(() =>
      beginLifecycleWriteTransaction(sqlite, "bad name; DROP TABLE x")
    ).toThrow(/Invalid lifecycle savepoint/u);
    expect(sqlite.isTransaction).toBe(false);
  });
});

describe("runtime epochs", () => {
  it("mints a distinct epoch per call", () => {
    const first = newRuntimeEpoch();
    const second = newRuntimeEpoch();
    expect(first).not.toBe(second);
    expect(first).toMatch(/^[0-9a-f-]{36}$/u);
  });
});
