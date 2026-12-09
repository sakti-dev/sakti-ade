import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { DatabaseSync } from "node:sqlite";

import { describe, expect, it } from "vite-plus/test";

import { openDb } from "../db.ts";

const withSqlite = (fn: (sqlite: DatabaseSync) => void): void => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-migration-23-"));
  const opened = openDb(path.join(dir, "history.db"));
  try {
    fn(opened.sqlite);
  } finally {
    opened.sqlite.close();
    fs.rmSync(dir, { force: true, recursive: true });
  }
};

const columns = (sqlite: DatabaseSync): readonly string[] =>
  (
    sqlite.prepare("PRAGMA table_info(orchestration_attempts)").all() as {
      name: string;
    }[]
  ).map((column) => column.name);

describe("migration 23: interrupted attempts and revival bookkeeping", () => {
  it("adds revival columns and widens the live-attempt index", () => {
    withSqlite((sqlite) => {
      expect(columns(sqlite)).toEqual(
        expect.arrayContaining(["revival_count", "last_revived_at"])
      );
      const index = sqlite
        .prepare(
          "SELECT sql FROM sqlite_master WHERE name = 'orchestration_attempts_one_live_idx'"
        )
        .get() as { sql: string };
      expect(index.sql).toContain("'interrupted'");
    });
  });

  it("keeps the columns and index stable when the database is reopened", () => {
    const dir = fs.mkdtempSync(
      path.join(os.tmpdir(), "sakti-migration-23-reopen-")
    );
    const dbPath = path.join(dir, "history.db");
    try {
      const first = openDb(dbPath);
      first.sqlite.close();
      const second = openDb(dbPath);
      try {
        expect(
          columns(second.sqlite).filter((name) => name === "revival_count")
        ).toHaveLength(1);
        expect(
          columns(second.sqlite).filter((name) => name === "last_revived_at")
        ).toHaveLength(1);
      } finally {
        second.sqlite.close();
      }
    } finally {
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});
