import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { DatabaseSync } from "node:sqlite";

import { describe, expect, it } from "vite-plus/test";

import { MIGRATIONS, openDb } from "../db.ts";

/** The migration under test: `parked` joins the one-live-attempt index. */
const MIGRATION_21 = MIGRATIONS.find((migration) => migration.id === 21);

/** Opens a throwaway history DB, runs the test body, then closes it. */
const withSqlite = (fn: (sqlite: DatabaseSync) => void): void => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-migration-21-"));
  const opened = openDb(path.join(dir, "history.db"));
  try {
    fn(opened.sqlite);
  } finally {
    opened.sqlite.close();
    fs.rmSync(dir, { force: true, recursive: true });
  }
};

/**
 * Seeds the minimal foreign-key chain an attempt needs: project -> Mission
 * workspace (+ the attempt's worker workspace) -> run -> task.
 */
const seed = (sqlite: DatabaseSync): void => {
  sqlite
    .prepare("INSERT INTO projects (id, name, root_path) VALUES (?, ?, ?)")
    .run("p", "P", "/tmp");
  sqlite
    .prepare(
      "INSERT INTO workspaces (id, project_id, kind, name) VALUES (?, ?, 'mission', ?)"
    )
    .run("m", "p", "M");
  sqlite
    .prepare(
      "INSERT INTO workspaces (id, project_id, kind, name) VALUES (?, ?, 'worker', ?)"
    )
    .run("w1", "p", "W1");
  sqlite
    .prepare(
      `INSERT INTO orchestration_runs (id, mission_workspace_id, mode, status)
       VALUES ('r', 'm', 'dag', 'running')`
    )
    .run();
  sqlite
    .prepare(
      `INSERT INTO orchestration_tasks (id, run_id, key, title, description, role, status)
       VALUES ('t', 'r', 'k', 'T', 'd', 'worker', 'ready')`
    )
    .run();
};

const insertAttempt = (
  sqlite: DatabaseSync,
  id: string,
  status: string,
  number = 1
): void => {
  sqlite
    .prepare(
      `INSERT INTO orchestration_attempts (id, task_id, attempt_number, worker_workspace_id,
         branch, worktree_path, status) VALUES (?, 't', ?, 'w1', 'b', '/tmp/a', ?)`
    )
    .run(id, number, status);
};

/** The index's `sql` text from `sqlite_master`, or null when it is absent. */
const indexSql = (sqlite: DatabaseSync): string | null =>
  (
    sqlite
      .prepare(
        "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?"
      )
      .get("orchestration_attempts_one_live_idx") as
      | { sql: string | null }
      | undefined
  )?.sql ?? null;

/** Replays migration 21's statements, the way a re-run would. */
const applyMigration21 = (sqlite: DatabaseSync): void => {
  if (MIGRATION_21 === undefined) {
    throw new Error("migration 21 is missing");
  }
  for (const statement of MIGRATION_21.statements) {
    sqlite.exec(statement);
  }
};

describe("migration 21: parked attempts are live", () => {
  it("recreates the one-live-attempt index with parked included", () => {
    withSqlite((sqlite) => {
      const sql = indexSql(sqlite);
      expect(sql).not.toBeNull();
      expect(sql).toContain("'parked'");
      expect(sql).toContain("'starting'");
      expect(sql).toContain("'running'");
    });
  });

  it("rejects a second live attempt for a parked task", () => {
    withSqlite((sqlite) => {
      seed(sqlite);
      insertAttempt(sqlite, "parked", "parked", 1);
      expect(() => insertAttempt(sqlite, "fresh", "starting", 2)).toThrow(
        /UNIQUE/u
      );
    });
  });

  it("allows a new attempt once the parked one settled", () => {
    withSqlite((sqlite) => {
      seed(sqlite);
      insertAttempt(sqlite, "parked", "failed", 1);
      insertAttempt(sqlite, "fresh", "starting", 2);
      expect(
        (
          sqlite
            .prepare(
              "SELECT status FROM orchestration_attempts WHERE id = 'fresh'"
            )
            .get() as { status: string } | undefined
        )?.status
      ).toBe("starting");
    });
  });

  it("settles a pre-migration duplicate of a parked and a running attempt", () => {
    withSqlite((sqlite) => {
      seed(sqlite);
      // The pre-21 bug is exactly this shape: a parked worker plus a claimed
      // replacement, both live. Building the index over it would fail and the
      // server would not start, so the migration settles the older row first.
      sqlite.exec("DROP INDEX IF EXISTS orchestration_attempts_one_live_idx");
      insertAttempt(sqlite, "parked", "parked", 1);
      insertAttempt(sqlite, "running", "running", 2);

      applyMigration21(sqlite);

      const live = sqlite
        .prepare(
          `SELECT count(*) AS n FROM orchestration_attempts
            WHERE status IN ('starting', 'running', 'parked')`
        )
        .get() as { n: number };
      expect(live.n).toBe(1);
      expect(indexSql(sqlite)).toContain("'parked'");
    });
  });

  it("is idempotent when re-applied", () => {
    withSqlite((sqlite) => {
      seed(sqlite);

      applyMigration21(sqlite);
      expect(() => applyMigration21(sqlite)).not.toThrow();
      expect(indexSql(sqlite)).toContain("'parked'");
    });
  });
});
