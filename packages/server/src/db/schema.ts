import { sql } from "drizzle-orm";
import { index, integer, sqliteTable, text, uniqueIndex } from "drizzle-orm/sqlite-core";

/**
 * Normalized ADE-owned history schema. `content_json` keeps the typed block
 * payload; `raw_payload_json` preserves the raw ACP frame for future custom
 * harnesses and debugging without schema churn.
 */

export const projects = sqliteTable(
  "projects",
  {
    id: text("id").primaryKey(),
    name: text("name").notNull(),
    rootPath: text("root_path").notNull(),
    defaultBranch: text("default_branch"),
    createdAt: text("created_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
    // Nullable in the database: the column is added by migration 3 via
    // ALTER TABLE, which cannot attach a CURRENT_TIMESTAMP default.
    updatedAt: text("updated_at"),
  },
  (table) => [uniqueIndex("projects_root_path_idx").on(table.rootPath)],
);

export const workspaces = sqliteTable(
  "workspaces",
  {
    id: text("id").primaryKey(),
    projectId: text("project_id")
      .notNull()
      .references(() => projects.id, { onDelete: "cascade" }),
    kind: text("kind", { enum: ["plan", "mission"] }).notNull(),
    name: text("name").notNull(),
    branch: text("branch"),
    worktreePath: text("worktree_path"),
    status: text("status", {
      enum: ["todo", "in_progress", "in_review", "done", "archived"],
    })
      .notNull()
      .default("todo"),
    harnessId: text("harness_id"),
    harnessSessionId: text("harness_session_id"),
    /**
     * Mission lifecycle phase (`onboarding` → `specify` → `build` → `review`
     * → `done`).
     */
    phase: text("phase", {
      enum: ["onboarding", "specify", "build", "review", "done"],
    })
      .notNull()
      .default("specify"),
    /** Mission workflow tier (`full` spec, `hotfix` fast path, `onboarding`). */
    workflow: text("workflow", {
      enum: ["full", "hotfix", "onboarding"],
    })
      .notNull()
      .default("full"),
    /** Branch the Mission worktree merges back into (usually `main`). */
    baseBranch: text("base_branch"),
    goal: text("goal"),
    specSummary: text("spec_summary"),
    reviewRound: integer("review_round").notNull().default(0),
    /** Serialized Approve to Build gate, replayed on reconnect. */
    pendingApprovalJson: text("pending_approval_json"),
    /** Persisted composer preference applied on the next session open. */
    modelId: text("model_id"),
    thinkingLevel: text("thinking_level"),
    /**
     * Client permission mode (`ask` | `accept_edits` | `full_access`). Decides
     * whether `agy` spawns with `--dangerously-skip-permissions`.
     */
    permissionMode: text("permission_mode"),
    /**
     * True when the workspace pinned its own Harness/Model/Thinking. False
     * means it follows the active Profile's config for its current role.
     */
    overridesProfile: integer("overrides_profile").notNull().default(0),
    /**
     * JSON array of `{ title, reason }` for background tools interrupted by a
     * cancel/restart; consumed (and cleared) by the next handoff summary.
     */
    interruptedBackgroundJson: text("interrupted_background_json"),
    nextSeq: integer("next_seq").notNull().default(1),
    createdAt: text("created_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
    updatedAt: text("updated_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
  },
  (table) => [index("workspaces_project_idx").on(table.projectId)],
);

export const turns = sqliteTable(
  "turns",
  {
    id: text("id").primaryKey(),
    workspaceId: text("workspace_id")
      .notNull()
      .references(() => workspaces.id, { onDelete: "cascade" }),
    seq: integer("seq").notNull(),
    status: text("status", {
      enum: ["streaming", "completed", "interrupted", "cancelled", "error"],
    })
      .notNull()
      .default("streaming"),
    harnessId: text("harness_id"),
    harnessSessionId: text("harness_session_id"),
    dispatchedAt: text("dispatched_at"),
    userText: text("user_text").notNull(),
    usageJson: text("usage_json"),
    createdAt: text("created_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
    completedAt: text("completed_at"),
  },
  (table) => [uniqueIndex("turns_workspace_seq_idx").on(table.workspaceId, table.seq)],
);

export const blocks = sqliteTable(
  "blocks",
  {
    id: text("id").primaryKey(),
    turnId: text("turn_id")
      .notNull()
      .references(() => turns.id, { onDelete: "cascade" }),
    workspaceId: text("workspace_id")
      .notNull()
      .references(() => workspaces.id, { onDelete: "cascade" }),
    seq: integer("seq").notNull(),
    kind: text("kind", {
      enum: ["text", "thinking", "tool_call", "diff", "permission", "notice"],
    }).notNull(),
    contentJson: text("content_json").notNull(),
    rawPayloadJson: text("raw_payload_json"),
    status: text("status", { enum: ["streaming", "settled"] })
      .notNull()
      .default("streaming"),
    createdAt: text("created_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
    updatedAt: text("updated_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
  },
  (table) => [
    index("blocks_turn_seq_idx").on(table.turnId, table.seq),
    index("blocks_workspace_idx").on(table.workspaceId),
  ],
);

export const pendingPermissions = sqliteTable(
  "pending_permissions",
  {
    id: text("id").primaryKey(),
    workspaceId: text("workspace_id")
      .notNull()
      .references(() => workspaces.id, { onDelete: "cascade" }),
    turnId: text("turn_id")
      .notNull()
      .references(() => turns.id, { onDelete: "cascade" }),
    toolCallId: text("tool_call_id").notNull(),
    title: text("title").notNull(),
    optionsJson: text("options_json").notNull(),
    status: text("status", { enum: ["pending", "resolved"] })
      .notNull()
      .default("pending"),
    createdAt: text("created_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
  },
  (table) => [index("pending_permissions_status_idx").on(table.status)],
);

/**
 * Durable server-owned follow-up queue. Messages enqueue while a workspace is
 * streaming and drain (head first) only after a turn completes.
 */
export const queuedMessages = sqliteTable(
  "queued_messages",
  {
    id: text("id").primaryKey(),
    workspaceId: text("workspace_id")
      .notNull()
      .references(() => workspaces.id, { onDelete: "cascade" }),
    position: integer("position").notNull(),
    text: text("text").notNull(),
    createdAt: text("created_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
  },
  (table) => [
    uniqueIndex("queued_messages_workspace_position_idx").on(table.workspaceId, table.position),
  ],
);

/**
 * Named per-role agent Profiles. `rolesJson` holds
 * `{ plan, specify, build, review }`, each with
 * `{ harnessId, modelId, thinkingLevel }`; a null `specify` inherits `plan`.
 */
export const profiles = sqliteTable("profiles", {
  id: text("id").primaryKey(),
  name: text("name").notNull(),
  isBuiltin: integer("is_builtin").notNull().default(0),
  rolesJson: text("roles_json").notNull(),
  createdAt: text("created_at")
    .notNull()
    .default(sql`(CURRENT_TIMESTAMP)`),
  updatedAt: text("updated_at")
    .notNull()
    .default(sql`(CURRENT_TIMESTAMP)`),
});

/**
 * Per-harness native session map (Phase 7): retains the last live
 * `harness_session_id` and highest delivered `last_seen_turn_seq` per
 * `(workspace_id, harness_id)` so `A -> B -> A` reattaches `A`'s native
 * session with only `B`'s delta turns, and `handoff_pending` ensures failed
 * first-turn handoffs are retried cleanly.
 */
export const workspaceHarnessSessions = sqliteTable(
  "workspace_harness_sessions",
  {
    workspaceId: text("workspace_id")
      .notNull()
      .references(() => workspaces.id, { onDelete: "cascade" }),
    harnessId: text("harness_id").notNull(),
    harnessSessionId: text("harness_session_id").notNull(),
    lastSeenTurnSeq: integer("last_seen_turn_seq").notNull().default(0),
    handoffPending: integer("handoff_pending").notNull().default(0),
    updatedAt: text("updated_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
  },
  (table) => [uniqueIndex("workspace_harness_sessions_pk").on(table.workspaceId, table.harnessId)],
);

/** App-wide JSON settings (`active_profile_id`). */
export const appSettings = sqliteTable("app_settings", {
  key: text("key").primaryKey(),
  value: text("value").notNull(),
  updatedAt: text("updated_at")
    .notNull()
    .default(sql`(CURRENT_TIMESTAMP)`),
});

/**
 * Per-harness settings: the user's binary path override plus the last live
 * `configOptions` catalog (passive session cache / **Refresh Models**).
 */
export const harnessSettings = sqliteTable("harness_settings", {
  harnessId: text("harness_id").primaryKey(),
  binaryPath: text("binary_path"),
  catalogJson: text("catalog_json"),
  updatedAt: text("updated_at")
    .notNull()
    .default(sql`(CURRENT_TIMESTAMP)`),
});

/**
 * Registered ACP providers (migration 11): the seeded built-ins
 * (`vibe-acp`, `antigravity`) plus user-registered registry agents and
 * custom command-line providers. `args_json` holds the launch args array.
 */
export const registeredProviders = sqliteTable("registered_providers", {
  id: text("id").primaryKey(),
  label: text("label").notNull(),
  source: text("source", {
    enum: ["builtin", "registry", "custom"],
  }).notNull(),
  registryAgentId: text("registry_agent_id"),
  command: text("command").notNull(),
  argsJson: text("args_json").notNull().default("[]"),
  dialectId: text("dialect_id").notNull().default("vibe-acp"),
  verified: integer("verified").notNull().default(0),
  installable: integer("installable").notNull().default(0),
  createdAt: text("created_at"),
  updatedAt: text("updated_at"),
});

/**
 * Silent Plan progress digests (migration 13): completed Missions enqueue a
 * structured payload that the server injects into the next outbound Plan
 * `session/prompt` only, never into persisted turn text. `delivered_turn_id`
 * is null until the prompt dispatch succeeds.
 */
export const planProgressUpdates = sqliteTable(
  "plan_progress_updates",
  {
    id: text("id").primaryKey(),
    projectId: text("project_id")
      .notNull()
      .references(() => projects.id, { onDelete: "cascade" }),
    missionId: text("mission_id").notNull(),
    payloadJson: text("payload_json").notNull(),
    createdAt: text("created_at").notNull(),
    deliveredTurnId: text("delivered_turn_id"),
  },
  (table) => [
    index("idx_plan_progress_pending").on(table.projectId, table.deliveredTurnId, table.createdAt),
  ],
);
