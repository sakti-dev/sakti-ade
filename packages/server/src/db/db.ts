import fs from "node:fs";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";

import { drizzle, type NodeSQLiteDatabase } from "drizzle-orm/node-sqlite";

import {
  DEFAULT_PROFILE_ID,
  DEFAULT_PROFILE_SEEDS,
} from "../profiles/profile-roles.ts";

export type Db = NodeSQLiteDatabase;

/** SQL string literal with single quotes doubled for seed statements. */
const sqlLiteral = (value: string): string =>
  `'${value.replaceAll("'", "''")}'`;

export interface Migration {
  readonly id: number;
  readonly name: string;
  readonly statements: readonly string[];
  /**
   * SQLite's table-rebuild recipe needs foreign key enforcement off, which is
   * a no-op inside a transaction: the runner disables it around the whole
   * migration and validates `PRAGMA foreign_key_check` before switching it
   * back on. Only needed when a rebuild drops a table other tables point at.
   */
  readonly disableForeignKeys?: boolean;
}

/** Every migration in apply order; exported so tests can replay one by id. */
export const MIGRATIONS: readonly Migration[] = [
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
      // Mission lifecycle columns. `phase` drives the specify/build/verify/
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
      // Named per-role Profiles (`plan` / `specify` / `build` / `verify`).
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
           ON CONFLICT(id) DO NOTHING`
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
    statements: [
      "ALTER TABLE workspaces ADD COLUMN workflow TEXT NOT NULL DEFAULT 'full'",
    ],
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
  {
    id: 14,
    name: "phase2-orchestration-graph",
    // `workspaces.kind` shipped with CHECK (kind IN ('plan', 'mission')) and
    // SQLite cannot alter a CHECK in place, so the column is rebuilt to admit
    // `worker` while the two Phase 2 columns are added. Dropping a table other
    // tables reference cascades deletes with foreign keys on, hence the
    // documented rebuild with enforcement disabled by the runner.
    disableForeignKeys: true,
    statements: [
      `CREATE TABLE workspaces_next (
        id TEXT PRIMARY KEY,
        project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
        kind TEXT NOT NULL DEFAULT 'plan' CHECK (kind IN ('plan', 'mission', 'worker')),
        name TEXT NOT NULL,
        branch TEXT,
        worktree_path TEXT,
        status TEXT NOT NULL DEFAULT 'todo'
          CHECK (status IN ('todo', 'in_progress', 'in_review', 'done', 'archived')),
        harness_id TEXT,
        harness_session_id TEXT,
        phase TEXT NOT NULL DEFAULT 'specify',
        workflow TEXT NOT NULL DEFAULT 'full',
        base_branch TEXT,
        goal TEXT,
        spec_summary TEXT,
        review_round INTEGER NOT NULL DEFAULT 0,
        pending_approval_json TEXT,
        model_id TEXT,
        thinking_level TEXT,
        permission_mode TEXT,
        overrides_profile INTEGER NOT NULL DEFAULT 0,
        interrupted_background_json TEXT,
        next_seq INTEGER NOT NULL DEFAULT 1,
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        updated_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        parent_workspace_id TEXT REFERENCES workspaces(id) ON DELETE CASCADE,
        orchestration_task_id TEXT
      )`,
      `INSERT INTO workspaces_next (
        id,
        project_id,
        kind,
        name,
        branch,
        worktree_path,
        status,
        harness_id,
        harness_session_id,
        phase,
        workflow,
        base_branch,
        goal,
        spec_summary,
        review_round,
        pending_approval_json,
        model_id,
        thinking_level,
        permission_mode,
        overrides_profile,
        interrupted_background_json,
        next_seq,
        created_at,
        updated_at
      )
      SELECT
        id,
        project_id,
        kind,
        name,
        branch,
        worktree_path,
        status,
        harness_id,
        harness_session_id,
        phase,
        workflow,
        base_branch,
        goal,
        spec_summary,
        review_round,
        pending_approval_json,
        model_id,
        thinking_level,
        permission_mode,
        overrides_profile,
        interrupted_background_json,
        next_seq,
        created_at,
        updated_at
      FROM workspaces`,
      "DROP TABLE workspaces",
      "ALTER TABLE workspaces_next RENAME TO workspaces",
      "CREATE INDEX IF NOT EXISTS workspaces_project_idx ON workspaces(project_id)",
      // One row per Mission `build` sequencing strategy.
      `CREATE TABLE IF NOT EXISTS orchestration_runs (
        id TEXT PRIMARY KEY,
        mission_workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        mode TEXT NOT NULL CHECK (mode IN ('seq', 'dag', 'max')),
        base_commit_sha TEXT,
        max_concurrent INTEGER NOT NULL DEFAULT 4,
        max_depth INTEGER NOT NULL DEFAULT 2,
        status TEXT NOT NULL DEFAULT 'running'
          CHECK (status IN ('running', 'paused', 'integrating', 'completed', 'failed', 'cancelled')),
        consumer_generation INTEGER NOT NULL DEFAULT 1,
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        completed_at TEXT
      )`,
      `CREATE INDEX IF NOT EXISTS orchestration_runs_mission_status_idx
        ON orchestration_runs(mission_workspace_id, status)`,
      `CREATE TABLE IF NOT EXISTS orchestration_tasks (
        id TEXT PRIMARY KEY,
        run_id TEXT NOT NULL REFERENCES orchestration_runs(id) ON DELETE CASCADE,
        key TEXT NOT NULL,
        title TEXT NOT NULL,
        description TEXT NOT NULL,
        role TEXT NOT NULL CHECK (role IN ('contract', 'worker', 'wire', 'verify')),
        status TEXT NOT NULL DEFAULT 'pending'
          CHECK (status IN ('pending', 'ready', 'running', 'parked', 'integrating', 'completed', 'failed', 'cancelled')),
        owned_paths_json TEXT NOT NULL DEFAULT '[]',
        output_schema_json TEXT,
        max_retries INTEGER NOT NULL DEFAULT 2,
        failure_count INTEGER NOT NULL DEFAULT 0,
        result_artifact_id TEXT,
        harness_id TEXT,
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        updated_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP)
      )`,
      `CREATE UNIQUE INDEX IF NOT EXISTS orchestration_tasks_run_key_idx
        ON orchestration_tasks(run_id, key)`,
      `CREATE TABLE IF NOT EXISTS orchestration_task_edges (
        run_id TEXT NOT NULL REFERENCES orchestration_runs(id) ON DELETE CASCADE,
        from_task_id TEXT NOT NULL REFERENCES orchestration_tasks(id) ON DELETE CASCADE,
        to_task_id TEXT NOT NULL REFERENCES orchestration_tasks(id) ON DELETE CASCADE,
        kind TEXT NOT NULL DEFAULT 'depends_on'
          CHECK (kind IN ('depends_on', 'contract_data')),
        PRIMARY KEY (from_task_id, to_task_id)
      )`,
      `CREATE INDEX IF NOT EXISTS orchestration_task_edges_run_to_idx
        ON orchestration_task_edges(run_id, to_task_id)`,
      `CREATE INDEX IF NOT EXISTS orchestration_task_edges_run_from_idx
        ON orchestration_task_edges(run_id, from_task_id)`,
      `CREATE TABLE IF NOT EXISTS orchestration_attempts (
        id TEXT PRIMARY KEY,
        task_id TEXT NOT NULL REFERENCES orchestration_tasks(id) ON DELETE CASCADE,
        attempt_number INTEGER NOT NULL,
        worker_workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        branch TEXT NOT NULL,
        worktree_path TEXT NOT NULL,
        status TEXT NOT NULL DEFAULT 'starting'
          CHECK (status IN ('starting', 'running', 'parked', 'completed', 'failed', 'circuit_broken', 'cancelled')),
        failed_stage TEXT
          CHECK (failed_stage IS NULL
            OR failed_stage IN ('worktree_create', 'session_start', 'execution', 'integration')),
        liveness TEXT NOT NULL DEFAULT 'live'
          CHECK (liveness IN ('live', 'exited', 'unverifiable')),
        last_error TEXT,
        started_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        ended_at TEXT
      )`,
      `CREATE INDEX IF NOT EXISTS orchestration_attempts_task_idx
        ON orchestration_attempts(task_id)`,
      `CREATE TABLE IF NOT EXISTS orchestration_artifacts (
        id TEXT PRIMARY KEY,
        task_id TEXT NOT NULL REFERENCES orchestration_tasks(id) ON DELETE CASCADE,
        attempt_id TEXT NOT NULL REFERENCES orchestration_attempts(id) ON DELETE CASCADE,
        summary TEXT NOT NULL,
        output_json TEXT,
        commit_sha TEXT,
        changed_files_json TEXT NOT NULL DEFAULT '[]',
        diff_stat_text TEXT,
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP)
      )`,
      `CREATE INDEX IF NOT EXISTS orchestration_artifacts_task_idx
        ON orchestration_artifacts(task_id)`,
      `CREATE TABLE IF NOT EXISTS orchestration_messages (
        id TEXT PRIMARY KEY,
        run_id TEXT NOT NULL REFERENCES orchestration_runs(id) ON DELETE CASCADE,
        task_id TEXT NOT NULL REFERENCES orchestration_tasks(id) ON DELETE CASCADE,
        attempt_id TEXT,
        sender TEXT NOT NULL CHECK (sender IN ('worker', 'leader', 'watchdog')),
        kind TEXT NOT NULL
          CHECK (kind IN ('question', 'stuck', 'progress', 'reply', 'steer', 'watchdog_alert')),
        body TEXT NOT NULL,
        metadata_json TEXT,
        delivery_state TEXT NOT NULL DEFAULT 'pending'
          CHECK (delivery_state IN ('pending', 'delivered', 'acknowledged')),
        generation INTEGER NOT NULL DEFAULT 1,
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP)
      )`,
      `CREATE INDEX IF NOT EXISTS orchestration_messages_run_idx
        ON orchestration_messages(run_id, created_at)`,
      `CREATE TABLE IF NOT EXISTS orchestration_mutation_receipts (
        scope_id TEXT NOT NULL,
        request_id TEXT NOT NULL,
        command_type TEXT NOT NULL,
        result_json TEXT NOT NULL,
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        PRIMARY KEY (scope_id, request_id)
      )`,
    ],
  },
  {
    id: 15,
    name: "orchestration-run-contract-freeze",
    // Contract Freeze context (`launch_workers` -> `startDagRun`) survives a
    // server restart and worker retries so every worker prompt can still point
    // at the shared interfaces the Leader already committed.
    statements: [
      "ALTER TABLE orchestration_runs ADD COLUMN contract_summary TEXT",
      "ALTER TABLE orchestration_runs ADD COLUMN contract_files_json TEXT",
    ],
  },
  {
    id: 16,
    name: "orchestration-task-todos",
    // The ordered `{ content, status }[]` checklist of every Work Slice, so a
    // worker's `update_todos` progress survives a restart and a task retry.
    statements: [
      "ALTER TABLE orchestration_tasks ADD COLUMN todos_json TEXT NOT NULL DEFAULT '[]'",
    ],
  },
  {
    id: 17,
    name: "workspace-pending-max-build",
    // The DAG planned at Approve to Build in `max` mode waits here while the
    // Leader freezes contracts, so a restart mid-Contract-Freeze still knows
    // which Work Slices `launch_workers` must fan out.
    statements: [
      "ALTER TABLE workspaces ADD COLUMN pending_max_build_json TEXT",
    ],
  },
  {
    id: 18,
    name: "rename-agent-review-phase-to-verify",
    // GLOSSARY.md names the agent verification loop **Adversarial Review**
    // (a loop inside In Progress) and reserves "review" for the human
    // **In Review** state, so the phase value, its round counter, and the
    // persisted Profile role key all drop the colliding name.
    statements: [
      "UPDATE workspaces SET phase = 'verify' WHERE phase = 'review'",
      "ALTER TABLE workspaces RENAME COLUMN review_round TO verify_round",
      "UPDATE profiles SET roles_json = replace(roles_json, '\"review\"', '\"verify\"')",
    ],
  },
  {
    id: 19,
    name: "orchestration-attempt-guards",
    // One live attempt per task, enforced by the storage layer instead of by
    // scheduler discipline. The settling statements come first: real user DBs
    // carry duplicate live attempts (and duplicate attempt numbers) from the
    // pre-guard era, and the unique indexes below would otherwise fail to
    // build and leave the server unable to start.
    statements: [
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
      // Duplicate `(task_id, attempt_number)` pairs get an offset derived from
      // their rowid, so the renumbered row cannot collide with a live number.
      `CREATE TEMP TABLE _dup_attempt_numbers AS
         SELECT rowid AS rid FROM orchestration_attempts
          WHERE rowid NOT IN (
            SELECT MIN(rowid) FROM orchestration_attempts GROUP BY task_id, attempt_number
          )`,
      `UPDATE orchestration_attempts
         SET attempt_number = attempt_number + 1000 + rowid
       WHERE rowid IN (SELECT rid FROM _dup_attempt_numbers)`,
      "DROP TABLE _dup_attempt_numbers",
      `CREATE UNIQUE INDEX IF NOT EXISTS orchestration_attempts_task_number_idx
         ON orchestration_attempts(task_id, attempt_number)`,
      `CREATE UNIQUE INDEX IF NOT EXISTS orchestration_attempts_one_live_idx
         ON orchestration_attempts(task_id) WHERE status IN ('starting', 'running')`,
      "ALTER TABLE orchestration_attempts ADD COLUMN runtime_epoch TEXT",
      "ALTER TABLE orchestration_attempts ADD COLUMN heartbeat_at TEXT",
      "ALTER TABLE orchestration_attempts ADD COLUMN updated_at TEXT",
      `CREATE TABLE IF NOT EXISTS orchestration_runtime (
        singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
        runtime_epoch TEXT NOT NULL,
        started_at TEXT NOT NULL
      )`,
    ],
  },
  {
    id: 20,
    name: "orchestration-attempt-worktree-released",
    // Ledger for the worktree sweeper: a settled attempt's directory is removed
    // once, and the flag makes the removal idempotent across sweeps and boots.
    // Existing attempts default to `0`, so the first sweep re-checks them.
    statements: [
      "ALTER TABLE orchestration_attempts ADD COLUMN worktree_released INTEGER NOT NULL DEFAULT 0",
    ],
  },
  {
    id: 21,
    name: "orchestration-parked-in-live-index",
    // A parked worker is live: its harness is attached and waiting on a Leader
    // reply. The migration-19 index ignored `parked`, so a retry could claim a
    // parked task's slot and leave two harnesses on one slice. The settling
    // statement runs first for the same reason as migration 19: a real DB can
    // already carry that bug's duplicate rows, and the index would otherwise
    // fail to build and leave the server unable to start.
    statements: [
      `UPDATE orchestration_attempts
         SET status = 'failed',
             ended_at = CURRENT_TIMESTAMP,
             last_error = 'settled by migration: duplicate live attempt (parked included)',
             failed_stage = 'execution'
       WHERE status IN ('starting', 'running', 'parked')
         AND rowid NOT IN (
           SELECT MAX(rowid) FROM orchestration_attempts
            WHERE status IN ('starting', 'running', 'parked') GROUP BY task_id
         )`,
      "DROP INDEX IF EXISTS orchestration_attempts_one_live_idx",
      `CREATE UNIQUE INDEX IF NOT EXISTS orchestration_attempts_one_live_idx
         ON orchestration_attempts(task_id) WHERE status IN ('starting', 'running', 'parked')`,
    ],
  },
  {
    id: 22,
    name: "orchestration-integration-marker",
    // The merge itself cannot be inside the settlement transaction, so an
    // attempt that dies between `git merge` and `complete_task` leaves the
    // Mission branch merged while its row still reads `running`. This marker
    // lets boot recovery resolve that window against git (is the worker branch
    // already an ancestor of the Mission branch?) instead of failing the
    // attempt and re-running work that already landed.
    statements: [
      "ALTER TABLE orchestration_attempts ADD COLUMN integration_started_at TEXT",
    ],
  },
  {
    id: 23,
    name: "orchestration-interrupted-revival",
    disableForeignKeys: true,
    // SQLite cannot remove a CHECK constraint in place. Rebuild both status
    // tables so existing installs accept `interrupted`, while preserving all
    // rows, foreign keys, and attempt/worktree bookkeeping.
    statements: [
      `CREATE TABLE orchestration_runs_next (
        id TEXT PRIMARY KEY,
        mission_workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        mode TEXT NOT NULL CHECK (mode IN ('seq', 'dag', 'max')),
        base_commit_sha TEXT,
        max_concurrent INTEGER NOT NULL DEFAULT 4,
        max_depth INTEGER NOT NULL DEFAULT 2,
        status TEXT NOT NULL DEFAULT 'running'
          CHECK (status IN ('running', 'paused', 'integrating', 'completed', 'failed', 'cancelled', 'interrupted')),
        consumer_generation INTEGER NOT NULL DEFAULT 1,
        created_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        completed_at TEXT,
        contract_summary TEXT,
        contract_files_json TEXT
      )`,
      `INSERT INTO orchestration_runs_next
        (id, mission_workspace_id, mode, base_commit_sha, max_concurrent, max_depth,
         status, consumer_generation, created_at, completed_at, contract_summary, contract_files_json)
       SELECT id, mission_workspace_id, mode, base_commit_sha, max_concurrent, max_depth,
         status, consumer_generation, created_at, completed_at, contract_summary, contract_files_json
         FROM orchestration_runs`,
      "DROP TABLE orchestration_runs",
      "ALTER TABLE orchestration_runs_next RENAME TO orchestration_runs",
      `CREATE INDEX orchestration_runs_mission_status_idx
        ON orchestration_runs(mission_workspace_id, status)`,
      `CREATE TABLE orchestration_attempts_next (
        id TEXT PRIMARY KEY,
        task_id TEXT NOT NULL REFERENCES orchestration_tasks(id) ON DELETE CASCADE,
        attempt_number INTEGER NOT NULL,
        worker_workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
        branch TEXT NOT NULL,
        worktree_path TEXT NOT NULL,
        status TEXT NOT NULL DEFAULT 'starting'
          CHECK (status IN ('starting', 'running', 'parked', 'completed', 'failed', 'circuit_broken', 'cancelled', 'interrupted')),
        failed_stage TEXT
          CHECK (failed_stage IS NULL OR failed_stage IN ('worktree_create', 'session_start', 'execution', 'integration')),
        liveness TEXT NOT NULL DEFAULT 'live'
          CHECK (liveness IN ('live', 'exited', 'unverifiable')),
        last_error TEXT,
        started_at TEXT NOT NULL DEFAULT (CURRENT_TIMESTAMP),
        ended_at TEXT,
        runtime_epoch TEXT,
        heartbeat_at TEXT,
        updated_at TEXT,
        worktree_released INTEGER NOT NULL DEFAULT 0,
        integration_started_at TEXT,
        revival_count INTEGER NOT NULL DEFAULT 0,
        last_revived_at TEXT
      )`,
      `INSERT INTO orchestration_attempts_next
        (id, task_id, attempt_number, worker_workspace_id, branch, worktree_path, status,
         failed_stage, liveness, last_error, started_at, ended_at, runtime_epoch, heartbeat_at,
         updated_at, worktree_released, integration_started_at)
       SELECT id, task_id, attempt_number, worker_workspace_id, branch, worktree_path, status,
         failed_stage, liveness, last_error, started_at, ended_at, runtime_epoch, heartbeat_at,
         updated_at, worktree_released, integration_started_at
         FROM orchestration_attempts`,
      "DROP TABLE orchestration_attempts",
      "ALTER TABLE orchestration_attempts_next RENAME TO orchestration_attempts",
      "CREATE INDEX orchestration_attempts_task_idx ON orchestration_attempts(task_id)",
      `CREATE UNIQUE INDEX orchestration_attempts_task_number_idx
        ON orchestration_attempts(task_id, attempt_number)`,
      `CREATE UNIQUE INDEX orchestration_attempts_one_live_idx
        ON orchestration_attempts(task_id)
        WHERE status IN ('starting', 'running', 'parked', 'interrupted')`,
    ],
  },
  {
    id: 24,
    name: "orchestration-review-handoff",
    statements: [
      `CREATE TABLE orchestration_review_handoffs (
        run_id TEXT PRIMARY KEY REFERENCES orchestration_runs(id) ON DELETE CASCADE,
        state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','accepted','failed')),
        failures INTEGER NOT NULL DEFAULT 0,
        retry_at INTEGER NOT NULL DEFAULT 0
      )`,
    ],
  },
  {
    id: 25,
    name: "persist-turn-verify-round",
    statements: ["ALTER TABLE turns ADD COLUMN verify_round INTEGER"],
  },
];

export interface OpenedDb {
  readonly db: Db;
  readonly sqlite: DatabaseSync;
}

/** True when a rebuild migration left rows pointing at missing parents. */
const hasForeignKeyViolation = (sqlite: DatabaseSync): boolean =>
  (sqlite.prepare("PRAGMA foreign_key_check").all() as unknown[]).length > 0;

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
    (
      sqlite.prepare("SELECT id FROM _migrations").all() as { id: number }[]
    ).map((row) => row.id)
  );

  const markApplied = sqlite.prepare(
    "INSERT INTO _migrations (id, name) VALUES (?, ?)"
  );

  for (const migration of MIGRATIONS) {
    if (applied.has(migration.id)) {
      continue;
    }
    const rebuildsTables = migration.disableForeignKeys === true;
    if (rebuildsTables) {
      sqlite.exec("PRAGMA foreign_keys = OFF");
    }
    try {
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
      if (rebuildsTables && hasForeignKeyViolation(sqlite)) {
        throw new Error(
          `migration ${migration.id} (${migration.name}) left foreign key violations`
        );
      }
    } finally {
      if (rebuildsTables) {
        sqlite.exec("PRAGMA foreign_keys = ON");
      }
    }
  }

  return { db: drizzle({ client: sqlite }), sqlite };
};
