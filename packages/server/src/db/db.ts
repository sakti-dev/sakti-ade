import fs from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";

import { drizzle, type NodeSQLiteDatabase } from "drizzle-orm/node-sqlite";

import { DEFAULT_PROFILE_ID, DEFAULT_PROFILE_SEEDS } from "../profiles/profile-roles.ts";

export type Db = NodeSQLiteDatabase;

/** SQL string literal with single quotes doubled for seed statements. */
const sqlLiteral = (value: string): string => `'${value.replaceAll("'", "''")}'`;

interface Migration {
  readonly id: number;
  readonly name: string;
  readonly statements: readonly string[];
}

const MIGRATIONS: readonly Migration[] = [
  {
    id: 1,
    name: "initial-history-schema",
    statements: [
      `CREATE TABLE IF NOT EXISTS projects (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        root_path TEXT NOT NULL,
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP)
      )`,
      `CREATE TABLE IF NOT EXISTS workspaces (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
        kind TEXT NOT NULL CHECK (kind IN ('plan', 'mission')),
        name TEXT NOT NULL,
        branch TEXT,
        worktree_path TEXT,
        status TEXT NOT NULL DEFAULT 'todo'
          CHECK (status IN ('todo', 'in_progress', 'in_review', 'done', 'archived')),
        harness_id TEXT,
        harness_session_id TEXT,
        next_seq INTEGER NOT NULL DEFAULT 1,
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        updated_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP)
      )`,
      `CREATE INDEX IF NOT EXISTS workspaces_project_idx ON workspaces(project_id)`,
      `CREATE TABLE IF NOT EXISTS turns (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        seq INTEGER NOT NULL,
        status TEXT NOT NULL DEFAULT 'streaming'
          CHECK (status IN ('streaming', 'completed', 'interrupted', 'cancelled', 'error')),
        harness_id TEXT,
        harness_session_id TEXT,
        user_text TEXT NOT NULL,
        usage_json TEXT,
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        completed_at TEXT
      )`,
      `CREATE UNIQUE INDEX IF NOT EXISTS turns_workspace_seq_idx ON turns(workspace_id, seq)`,
      `CREATE TABLE IF NOT EXISTS blocks (
        id TEXT PRIMARY KEY,
        turn_id TEXT NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
        workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        seq INTEGER NOT NULL,
        kind TEXT NOT NULL CHECK (kind IN ('text', 'thinking', 'tool_call', 'diff', 'permission')),
        content_json TEXT NOT NULL,
        raw_payload_json TEXT,
        status TEXT NOT NULL DEFAULT 'streaming' CHECK (status IN ('streaming', 'settled')),
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        updated_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP)
      )`,
      `CREATE INDEX IF NOT EXISTS blocks_turn_seq_idx ON blocks(turn_id, seq)`,
      `CREATE INDEX IF NOT EXISTS blocks_workspace_idx ON blocks(workspace_id)`,
      `CREATE TABLE IF NOT EXISTS pending_permissions (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        turn_id TEXT NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
        tool_call_id TEXT NOT NULL,
        title TEXT NOT NULL,
        options_json TEXT NOT NULL,
        status TEXT NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'resolved')),
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP)
      )`,
      `CREATE INDEX IF NOT EXISTS pending_permissions_status_idx ON pending_permissions(status)`,
    ],
  },
  {
    id: 2,
    name: "queued-messages",
    statements: [
      `CREATE TABLE IF NOT EXISTS queued_messages (
        id TEXT PRIMARY KEY,
        workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        position INTEGER NOT NULL,
        text TEXT NOT NULL,
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP)
      )`,
      `CREATE UNIQUE INDEX IF NOT EXISTS queued_messages_workspace_position_idx
        ON queued_messages(workspace_id, position)`,
    ],
  },
  {
    id: 3,
    name: "projects-default-branch-unique-root",
    statements: [
      "ALTER TABLE projects ADD COLUMN default_branch TEXT",
      "ALTER TABLE projects ADD COLUMN updated_at TEXT",
      "UPDATE projects SET updated_at = created_at WHERE updated_at IS NULL",
      // Registered roots are unique: keep the oldest row per root_path.
      `DELETE FROM projects
       WHERE rowid NOT IN (SELECT MIN(rowid) FROM projects GROUP BY root_path)`,
      "CREATE UNIQUE INDEX IF NOT EXISTS projects_root_path_idx ON projects(root_path)",
    ],
  },
  {
    id: 4,
    name: "workspace-config-preferences-and-notice-blocks",
    statements: [
      "ALTER TABLE workspaces ADD COLUMN model_id TEXT",
      "ALTER TABLE workspaces ADD COLUMN thinking_level TEXT",
      // Rebuild `blocks` so `kind` accepts timeline notice/divider rows.
      // SQLite cannot alter a CHECK constraint; copy-and-replace is safe for
      // both fresh databases (created without 'notice') and existing ones.
      `CREATE TABLE blocks_new (
        id TEXT PRIMARY KEY,
        turn_id TEXT NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
        workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        seq INTEGER NOT NULL,
        kind TEXT NOT NULL CHECK (kind IN ('text', 'thinking', 'tool_call', 'diff', 'permission', 'notice')),
        content_json TEXT NOT NULL,
        raw_payload_json TEXT,
        status TEXT NOT NULL DEFAULT 'streaming' CHECK (status IN ('streaming', 'settled')),
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        updated_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP)
      )`,
      `INSERT INTO blocks_new
         (id, turn_id, workspace_id, seq, kind, content_json, raw_payload_json, status, created_at, updated_at)
       SELECT id, turn_id, workspace_id, seq, kind, content_json, raw_payload_json, status, created_at, updated_at
       FROM blocks`,
      "DROP TABLE blocks",
      "ALTER TABLE blocks_new RENAME TO blocks",
      "CREATE INDEX IF NOT EXISTS blocks_turn_seq_idx ON blocks(turn_id, seq)",
      "CREATE INDEX IF NOT EXISTS blocks_workspace_idx ON blocks(workspace_id)",
    ],
  },
  {
    id: 5,
    name: "mission-phase-worktree-and-approval-gate",
    statements: [
      // Mission lifecycle columns. `phase` drives the specify/build/review/
      // done state machine independently of the coarse review status, and
      // `pending_approval_json` persists the inline Approve to Build gate so
      // it replays on subscribe/reconnect instead of living only in memory.
      "ALTER TABLE workspaces ADD COLUMN phase TEXT NOT NULL DEFAULT 'specify'",
      "ALTER TABLE workspaces ADD COLUMN base_branch TEXT",
      "ALTER TABLE workspaces ADD COLUMN goal TEXT",
      "ALTER TABLE workspaces ADD COLUMN spec_summary TEXT",
      "ALTER TABLE workspaces ADD COLUMN review_round INTEGER NOT NULL DEFAULT 0",
      "ALTER TABLE workspaces ADD COLUMN pending_approval_json TEXT",
      // Plan workspaces are already running: they never go through the
      // mission phases, so park them at the terminal phase.
      "UPDATE workspaces SET phase = 'done' WHERE kind = 'plan'",
    ],
  },
  {
    id: 6,
    name: "workspace-harness-and-permission-mode",
    statements: [
      // Per-workspace permission mode (`ask` | `accept_edits` |
      // `full_access`). Persisted so a workspace that runs `agy` with
      // `--dangerously-skip-permissions` keeps its full-access spawn flag
      // across restarts instead of silently downgrading.
      "ALTER TABLE workspaces ADD COLUMN permission_mode TEXT",
      // Harnesses remember the binary that last answered `initialize` so the
      // registry can honour per-harness overrides without re-probing.
      `CREATE TABLE IF NOT EXISTS harness_settings (
        harness_id TEXT PRIMARY KEY,
        binary_path TEXT,
        updated_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP)
      )`,
    ],
  },
  {
    id: 7,
    name: "profiles-settings-and-profile-overrides",
    statements: [
      // Named per-role Profiles (`plan` / `specify` / `build` / `review`).
      // `roles_json` stores `{ harnessId, modelId, thinkingLevel }` per role;
      // a null `specify` inherits `plan`, and null model/thinking mean
      // "harness default" so nothing fakes a model label before discovery.
      `CREATE TABLE IF NOT EXISTS profiles (
        id TEXT PRIMARY KEY,
        name TEXT NOT NULL,
        is_builtin INTEGER NOT NULL DEFAULT 0,
        roles_json TEXT NOT NULL,
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        updated_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP)
      )`,
      // Tiny JSON key/value store for app-wide settings (`active_profile_id`).
      `CREATE TABLE IF NOT EXISTS app_settings (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL,
        updated_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP)
      )`,
      // Cached live ACP `configOptions` per harness, written passively
      // whenever a session opens and refreshed by **Refresh Models**.
      "ALTER TABLE harness_settings ADD COLUMN catalog_json TEXT",
      // True when a workspace pinned its own Harness/Model/Thinking instead of
      // following the active Profile's role config.
      "ALTER TABLE workspaces ADD COLUMN overrides_profile INTEGER NOT NULL DEFAULT 0",
      ...DEFAULT_PROFILE_SEEDS.map(
        (seed) =>
          `INSERT INTO profiles (id, name, is_builtin, roles_json)
           VALUES (${sqlLiteral(seed.id)}, ${sqlLiteral(seed.name)}, 1, ${sqlLiteral(JSON.stringify(seed.roles))})
           ON CONFLICT(id) DO NOTHING`,
      ),
      `INSERT INTO app_settings (key, value)
       VALUES ('active_profile_id', ${sqlLiteral(JSON.stringify(DEFAULT_PROFILE_ID))})
       ON CONFLICT(key) DO NOTHING`,
    ],
  },
  {
    id: 8,
    name: "interrupted-background-work-notes",
    statements: [
      // JSON array of `{ title, reason }` entries for background tools that
      // were still running when the workspace lost its turn/connection; the
      // next handoff summary appends a concise note and clears the column.
      "ALTER TABLE workspaces ADD COLUMN interrupted_background_json TEXT",
    ],
  },
  {
    id: 9,
    name: "pre-dispatch-crash-recovery",
    statements: [
      // Set immediately before `connection.prompt(text)` so crash recovery can
      // separate sent turns (`interrupted`) from pre-dispatch crashes
      // (cancelled + restored back into `queued_messages`).
      "ALTER TABLE turns ADD COLUMN dispatched_at TEXT",
    ],
  },
  {
    id: 10,
    name: "workspace-harness-sessions",
    statements: [
      `CREATE TABLE IF NOT EXISTS workspace_harness_sessions (
        workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        harness_id TEXT NOT NULL,
        harness_session_id TEXT NOT NULL,
        last_seen_turn_seq INTEGER NOT NULL DEFAULT 0,
        handoff_pending INTEGER NOT NULL DEFAULT 0,
        updated_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        PRIMARY KEY (workspace_id, harness_id)
      )`,
      // Backfill existing workspace session pointers so upgrades keep their
      // native session map accurate right away.
      `INSERT OR IGNORE INTO workspace_harness_sessions (
        workspace_id,
        harness_id,
        harness_session_id,
        last_seen_turn_seq,
        handoff_pending,
        updated_at
      )
      SELECT
        w.id,
        w.harness_id,
        w.harness_session_id,
        COALESCE((SELECT MAX(t.seq) FROM turns t WHERE t.workspace_id = w.id), 0),
        0,
        w.updated_at
      FROM workspaces w
      WHERE w.harness_id IS NOT NULL AND w.harness_session_id IS NOT NULL`,
    ],
  },
  {
    id: 11,
    name: "registered-acp-providers",
    statements: [
      // Registered ACP providers: seeded built-ins plus user-registered
      // registry agents and custom command-line providers. Built-ins are
      // undeletable (`source = 'builtin'`); `args_json` holds the launch
      // args array and `dialect_id` selects the ACP dialect.
      `CREATE TABLE IF NOT EXISTS registered_providers (
        id TEXT PRIMARY KEY,
        label TEXT NOT NULL,
        source TEXT NOT NULL CHECK (source IN ('builtin', 'registry', 'custom')),
        registry_agent_id TEXT,
        command TEXT NOT NULL,
        args_json TEXT NOT NULL DEFAULT '[]',
        dialect_id TEXT NOT NULL DEFAULT 'vibe-acp',
        verified INTEGER NOT NULL DEFAULT 0,
        installable INTEGER NOT NULL DEFAULT 0,
        created_at TEXT,
        updated_at TEXT
      )`,
      `INSERT INTO registered_providers
         (id, label, source, registry_agent_id, command, args_json, dialect_id, verified, installable)
       VALUES
         ('vibe-acp', 'Mistral Vibe', 'builtin', 'mistral-vibe', 'vibe-acp', '[]', 'vibe-acp', 1, 1),
         ('antigravity', 'Antigravity', 'builtin', NULL, 'agy', '["acp", "--disable-telemetry"]', 'antigravity', 1, 0)
       ON CONFLICT(id) DO NOTHING`,
    ],
  },
  {
    id: 12,
    name: "mission-workflow-tier",
    statements: ["ALTER TABLE workspaces ADD COLUMN workflow TEXT NOT NULL DEFAULT 'full'"],
  },
  {
    id: 13,
    name: "plan-progress-updates",
    statements: [
      // Silent Plan progress digests: completed Missions enqueue a structured
      // payload here; the server injects undelivered rows into the next
      // outbound Plan `session/prompt` and stamps `delivered_turn_id`.
      `CREATE TABLE IF NOT EXISTS plan_progress_updates (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
        mission_id TEXT NOT NULL,
        payload_json TEXT NOT NULL,
        created_at TEXT NOT NULL,
        delivered_turn_id TEXT
      )`,
      `CREATE INDEX IF NOT EXISTS idx_plan_progress_pending
        ON plan_progress_updates(project_id, delivered_turn_id, created_at)`,
    ],
  },
];

export interface OpenedDb {
  readonly db: Db;
  readonly sqlite: DatabaseSync;
}

export const openDb = (dbPath: string): OpenedDb => {
  fs.mkdirSync(path.dirname(dbPath), { recursive: true });
  const sqlite = new DatabaseSync(dbPath);
  sqlite.exec("PRAGMA journal_mode = WAL;");
  sqlite.exec("PRAGMA synchronous = NORMAL;");
  sqlite.exec("PRAGMA foreign_keys = ON;");

  sqlite.exec(`CREATE TABLE IF NOT EXISTS _migrations (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    applied_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP)
  )`);

  const applied = new Set(
    (sqlite.prepare("SELECT id FROM _migrations").all() as { id: number }[]).map((row) => row.id),
  );

  const markApplied = sqlite.prepare("INSERT INTO _migrations (id, name) VALUES (?, ?)");

  for (const migration of MIGRATIONS) {
    if (applied.has(migration.id)) {
      continue;
    }
    sqlite.exec("BEGIN");
    try {
      for (const statement of migration.statements) {
        sqlite.exec(statement);
      }
      markApplied.run(migration.id, migration.name);
      sqlite.exec("COMMIT");
    } catch (error) {
      sqlite.exec("ROLLBACK");
      throw error;
    }
  }

  return { db: drizzle({ client: sqlite }), sqlite };
};
