import { sql } from "drizzle-orm";
import {
  index,
  integer,
  sqliteTable,
  text,
  uniqueIndex,
} from "drizzle-orm/sqlite-core";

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
  (table) => [uniqueIndex("projects_root_path_idx").on(table.rootPath)]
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
    /** Mission lifecycle phase (`specify` → `build` → `review` → `done`). */
    phase: text("phase", {
      enum: ["specify", "build", "review", "done"],
    })
      .notNull()
      .default("specify"),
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
    nextSeq: integer("next_seq").notNull().default(1),
    createdAt: text("created_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
    updatedAt: text("updated_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
  },
  (table) => [index("workspaces_project_idx").on(table.projectId)]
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
    userText: text("user_text").notNull(),
    usageJson: text("usage_json"),
    createdAt: text("created_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
    completedAt: text("completed_at"),
  },
  (table) => [
    uniqueIndex("turns_workspace_seq_idx").on(table.workspaceId, table.seq),
  ]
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
  ]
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
  (table) => [index("pending_permissions_status_idx").on(table.status)]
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
    uniqueIndex("queued_messages_workspace_position_idx").on(
      table.workspaceId,
      table.position
    ),
  ]
);
