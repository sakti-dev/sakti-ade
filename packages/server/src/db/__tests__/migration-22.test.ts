import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { DatabaseSync } from "node:sqlite";

import { describe, expect, it } from "vite-plus/test";

import { MIGRATIONS, openDb } from "../db.ts";

/** The migration under test: the in-flight merge marker. */
const MIGRATION_22 = MIGRATIONS.find((migration) => migration.id === 22);

const withSqlite = (fn: (sqlite: DatabaseSync) => void): void => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-migration-22-"));
  const opened = openDb(path.join(dir, "history.db"));
  try {
    fn(opened.sqlite);
  } finally {
    opened.sqlite.close();
    fs.rmSync(dir, { force: true, recursive: true });
  }
};

const columns = (sqlite: DatabaseSync): readonly string[] =>
  (sqlite.prepare("PRAGMA table_info(orchestration_attempts)").all() as { name: string }[]).map(
    (column) => column.name,
  );

const applyMigration22 = (sqlite: DatabaseSync): void => {
  if (MIGRATION_22 === undefined) {
    throw new Error("migration 22 is missing");
  }
  for (const statement of MIGRATION_22.statements) {
    sqlite.exec(statement);
  }
};

describe("migration 22: integration marker", () => {
  it("adds the integration_started_at column", () => {
    withSqlite((sqlite) => {
      expect(columns(sqlite)).toContain("integration_started_at");
    });
  });

  it("rejects a replay instead of duplicating the column", () => {
    withSqlite((sqlite) => {
      // SQLite rejects a second ADD COLUMN, so the replay must fail loudly for a
      // half-applied migration rather than silently duplicating state; what
      // matters here is that the column and its shape are stable.
      expect(columns(sqlite).filter((name) => name === "integration_started_at")).toHaveLength(1);
      expect(() => applyMigration22(sqlite)).toThrow(/duplicate column name/u);
      expect(columns(sqlite).filter((name) => name === "integration_started_at")).toHaveLength(1);
    });
  });
});
