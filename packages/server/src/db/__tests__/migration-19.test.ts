import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { DatabaseSync } from "node:sqlite";

import { describe, expect, it } from "vite-plus/test";

import { openDb } from "../db.ts";

/** Opens a throwaway history DB, runs the test body, then closes it. */
const withSqlite = (fn: (sqlite: DatabaseSync) => void): void => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-migration-19-"));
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
    .prepare("INSERT INTO workspaces (id, project_id, kind, name) VALUES (?, ?, 'mission', ?)")
    .run("m", "p", "M");
  sqlite
    .prepare("INSERT INTO workspaces (id, project_id, kind, name) VALUES (?, ?, 'worker', ?)")
    .run("w1", "p", "W1");
  sqlite
    .prepare(
      `INSERT INTO orchestration_runs (id, mission_workspace_id, mode, status)
       VALUES ('r', 'm', 'dag', 'running')`,
    )
    .run();
  sqlite
    .prepare(
      `INSERT INTO orchestration_tasks (id, run_id, key, title, description, role, status)
       VALUES ('t', 'r', 'k', 'T', 'd', 'worker', 'ready')`,
    )
    .run();
};

const insertAttempt = (sqlite: DatabaseSync, id: string, status: string, number = 1): void => {
  sqlite
    .prepare(
      `INSERT INTO orchestration_attempts (id, task_id, attempt_number, worker_workspace_id,
         branch, worktree_path, status) VALUES (?, 't', ?, 'w1', 'b', '/tmp/a', ?)`,
    )
    .run(id, number, status);
};

const attemptStatus = (sqlite: DatabaseSync, id: string): string | undefined =>
  (
    sqlite.prepare("SELECT status FROM orchestration_attempts WHERE id = ?").get(id) as
      | { status: string }
      | undefined
  )?.status;

describe("migration 19: orchestration attempt guards", () => {
  it("rejects a second live attempt for one task", () => {
    withSqlite((sqlite) => {
      seed(sqlite);
      insertAttempt(sqlite, "a1", "running", 1);
      expect(() => insertAttempt(sqlite, "a2", "starting", 2)).toThrow(/UNIQUE/u);
    });
  });

  it("rejects a duplicate attempt number", () => {
    withSqlite((sqlite) => {
      seed(sqlite);
      insertAttempt(sqlite, "a1", "failed", 1);
      expect(() => insertAttempt(sqlite, "a2", "failed", 1)).toThrow(/UNIQUE/u);
    });
  });

  it("still allows a new attempt once the previous one settled", () => {
    withSqlite((sqlite) => {
      seed(sqlite);
      insertAttempt(sqlite, "a1", "failed", 1);
      insertAttempt(sqlite, "a2", "starting", 2);
      expect(attemptStatus(sqlite, "a2")).toBe("starting");
    });
  });

  it("settles pre-existing duplicate live attempts before the index is built", () => {
    withSqlite((sqlite) => {
      // Replay the pre-guard era: the unique index cannot exist yet, so two live
      // attempts for one task are insertable, and the migration's settling
      // statement must reduce them to exactly one.
      seed(sqlite);
      sqlite.exec("DROP INDEX IF EXISTS orchestration_attempts_one_live_idx");
      insertAttempt(sqlite, "old", "running", 1);
      insertAttempt(sqlite, "new", "running", 2);
      sqlite.exec(
        `UPDATE orchestration_attempts
           SET status = 'failed',
               ended_at = CURRENT_TIMESTAMP,
               last_error = 'settled by migration: duplicate live attempt',
               failed_stage = 'execution'
         WHERE status IN ('starting', 'running')
           AND rowid NOT IN (
             SELECT MAX(rowid) FROM orchestration_attempts
              WHERE status IN ('starting', 'running') GROUP BY task_id
           )`,
      );
      const live = sqlite
        .prepare(
          `SELECT count(*) AS n FROM orchestration_attempts
            WHERE status IN ('starting', 'running')`,
        )
        .get() as { n: number };
      expect(live.n).toBe(1);
      expect(attemptStatus(sqlite, "old")).toBe("failed");
      expect(attemptStatus(sqlite, "new")).toBe("running");
    });
  });

  it("adds epoch, heartbeat and runtime table", () => {
    withSqlite((sqlite) => {
      const columns = sqlite.prepare("PRAGMA table_info(orchestration_attempts)").all() as {
        name: string;
      }[];
      expect(columns.map((column) => column.name)).toEqual(
        expect.arrayContaining(["runtime_epoch", "heartbeat_at", "updated_at"]),
      );
      expect(sqlite.prepare("SELECT COUNT(*) AS n FROM orchestration_runtime").get()).toEqual({
        n: 0,
      });
    });
  });
});
