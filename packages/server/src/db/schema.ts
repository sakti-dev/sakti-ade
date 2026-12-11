import { sql } from "drizzle-orm";
import {
  index,
  integer,
  primaryKey,
  sqliteTable,
  text,
  uniqueIndex,
} from "drizzle-orm/sqlite-core";

import type { WorkspaceKind } from "../protocol.ts";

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
    /**
     * `plan` is the pinned project workspace, `mission` a worktree-scoped
     * Mission, and `worker` a Mission-scoped task worktree spawned by Phase 2
     * inner orchestration.
     */
    kind: text("kind").$type<WorkspaceKind>().notNull().default("plan"),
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
     * Mission lifecycle phase (`onboarding` → `specify` → `build` → `verify`
     * → `done`).
     */
    phase: text("phase", {
      enum: ["onboarding", "specify", "build", "verify", "done"],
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
    verifyRound: integer("verify_round").notNull().default(0),
    /** Serialized Approve to Build gate, replayed on reconnect. */
    pendingApprovalJson: text("pending_approval_json"),
    /**
     * Serialized **Max Parallel** DAG a Mission holds while its Leader runs the
     * **Contract Freeze** turn, so the planned Work Slices survive a restart
     * instead of being lost between `launch_workers` and Approve to Build.
     */
    pendingMaxBuildJson: text("pending_max_build_json"),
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
    /** Mission that owns a `worker` workspace (null for Plan and Missions). */
    parentWorkspaceId: text("parent_workspace_id"),
    /** Graph task a `worker` workspace is executing (null otherwise). */
    orchestrationTaskId: text("orchestration_task_id"),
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
    dispatchedAt: text("dispatched_at"),
    userText: text("user_text").notNull(),
    verifyRound: integer("verify_round"),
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

/**
 * Named per-role agent Profiles. `rolesJson` holds
 * `{ plan, specify, build, verify }`, each with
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
  (table) => [
    uniqueIndex("workspace_harness_sessions_pk").on(
      table.workspaceId,
      table.harnessId
    ),
  ]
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
    index("idx_plan_progress_pending").on(
      table.projectId,
      table.deliveredTurnId,
      table.createdAt
    ),
  ]
);

/**
 * Phase 2 inner orchestration (migration 14). One row per Mission `build`
 * sequencing strategy: `seq` keeps the Phase 1 leader loop while `dag` / `max`
 * fan the validated task graph out across parallel worker workspaces.
 */
export const orchestrationRuns = sqliteTable(
  "orchestration_runs",
  {
    id: text("id").primaryKey(),
    missionWorkspaceId: text("mission_workspace_id")
      .notNull()
      .references(() => workspaces.id, { onDelete: "cascade" }),
    mode: text("mode", { enum: ["seq", "dag", "max"] }).notNull(),
    baseCommitSha: text("base_commit_sha"),
    /**
     * Contract Freeze context the Leader handed to `launch_workers`
     * (migration 15): the prose summary of the frozen shared interfaces and the
     * repo-relative contract files every worker prompt points at.
     */
    contractSummary: text("contract_summary"),
    contractFilesJson: text("contract_files_json"),
    maxConcurrent: integer("max_concurrent").notNull().default(4),
    maxDepth: integer("max_depth").notNull().default(2),
    status: text("status", {
      enum: [
        "running",
        "paused",
        "integrating",
        "completed",
        "failed",
        "cancelled",
        "interrupted",
      ],
    })
      .notNull()
      .default("running"),
    /**
     * Bumped whenever a supervisor (re)starts consuming this run so stale
     * wake packets from an older consumer are ignored.
     */
    consumerGeneration: integer("consumer_generation").notNull().default(1),
    createdAt: text("created_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
    completedAt: text("completed_at"),
  },
  (table) => [
    index("orchestration_runs_mission_status_idx").on(
      table.missionWorkspaceId,
      table.status
    ),
  ]
);

/** One durable obligation to start the first review after worker integration. */
export const orchestrationReviewHandoffs = sqliteTable(
  "orchestration_review_handoffs",
  {
    runId: text("run_id")
      .primaryKey()
      .references(() => orchestrationRuns.id, { onDelete: "cascade" }),
    state: text("state", { enum: ["pending", "accepted", "failed"] })
      .notNull()
      .default("pending"),
    failures: integer("failures").notNull().default(0),
    retryAt: integer("retry_at").notNull().default(0),
  }
);

/** One node of a run's task DAG; `key` is the stable spec key (`(runId, key)` unique). */
export const orchestrationTasks = sqliteTable(
  "orchestration_tasks",
  {
    id: text("id").primaryKey(),
    runId: text("run_id")
      .notNull()
      .references(() => orchestrationRuns.id, { onDelete: "cascade" }),
    key: text("key").notNull(),
    title: text("title").notNull(),
    description: text("description").notNull(),
    role: text("role", {
      enum: ["contract", "worker", "wire", "verify"],
    }).notNull(),
    status: text("status", {
      enum: [
        "pending",
        "ready",
        "running",
        "parked",
        "integrating",
        "completed",
        "failed",
        "cancelled",
      ],
    })
      .notNull()
      .default("pending"),
    ownedPathsJson: text("owned_paths_json").notNull().default("[]"),
    /** Ordered `{ content, status }[]` worker checklist for this Work Slice. */
    todosJson: text("todos_json").notNull().default("[]"),
    outputSchemaJson: text("output_schema_json"),
    maxRetries: integer("max_retries").notNull().default(2),
    failureCount: integer("failure_count").notNull().default(0),
    resultArtifactId: text("result_artifact_id"),
    harnessId: text("harness_id"),
    createdAt: text("created_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
    updatedAt: text("updated_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
  },
  (table) => [
    uniqueIndex("orchestration_tasks_run_key_idx").on(table.runId, table.key),
  ]
);

/**
 * A directed dependency between two tasks of the same run. `depends_on` is a
 * hard execution order; `contract_data` also carries the Step 0 contract
 * payload into `max` mode workers.
 */
export const orchestrationTaskEdges = sqliteTable(
  "orchestration_task_edges",
  {
    runId: text("run_id")
      .notNull()
      .references(() => orchestrationRuns.id, { onDelete: "cascade" }),
    fromTaskId: text("from_task_id")
      .notNull()
      .references(() => orchestrationTasks.id, { onDelete: "cascade" }),
    toTaskId: text("to_task_id")
      .notNull()
      .references(() => orchestrationTasks.id, { onDelete: "cascade" }),
    kind: text("kind", { enum: ["depends_on", "contract_data"] })
      .notNull()
      .default("depends_on"),
  },
  (table) => [
    primaryKey({ columns: [table.fromTaskId, table.toTaskId] }),
    index("orchestration_task_edges_run_to_idx").on(
      table.runId,
      table.toTaskId
    ),
    index("orchestration_task_edges_run_from_idx").on(
      table.runId,
      table.fromTaskId
    ),
  ]
);

/**
 * One worker spawn attempt for a task. `failed_stage` records where a failed
 * attempt died so the circuit breaker can tell a worktree problem from an
 * execution problem.
 */
export const orchestrationAttempts = sqliteTable(
  "orchestration_attempts",
  {
    id: text("id").primaryKey(),
    taskId: text("task_id")
      .notNull()
      .references(() => orchestrationTasks.id, { onDelete: "cascade" }),
    attemptNumber: integer("attempt_number").notNull(),
    workerWorkspaceId: text("worker_workspace_id")
      .notNull()
      .references(() => workspaces.id, { onDelete: "cascade" }),
    branch: text("branch").notNull(),
    worktreePath: text("worktree_path").notNull(),
    status: text("status", {
      enum: [
        "starting",
        "running",
        "parked",
        "completed",
        "failed",
        "circuit_broken",
        "cancelled",
        "interrupted",
      ],
    })
      .notNull()
      .default("starting"),
    failedStage: text("failed_stage", {
      enum: ["worktree_create", "session_start", "execution", "integration"],
    }),
    /** Whether the worker session is still alive per the last heartbeat. */
    liveness: text("liveness", { enum: ["live", "exited", "unverifiable"] })
      .notNull()
      .default("live"),
    lastError: text("last_error"),
    startedAt: text("started_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
    endedAt: text("ended_at"),
    /** Boot epoch that spawned this attempt; attempts from earlier epochs are settled at startup. */
    runtimeEpoch: text("runtime_epoch"),
    /** Last evidence the worker produced output; the reaper settles attempts whose heartbeat goes stale. */
    heartbeatAt: text("heartbeat_at"),
    updatedAt: text("updated_at"),
    /** 1 once the worktree sweeper removed this attempt's directory (migration 20). */
    worktreeReleased: integer("worktree_released").notNull().default(0),
    /** Set while this attempt's branch is being merged; boot resolves it against git (migration 22). */
    integrationStartedAt: text("integration_started_at"),
    /** Number of in-place revivals after restarts (migration 23). */
    revivalCount: integer("revival_count").notNull().default(0),
    /** When this attempt was most recently revived in place (migration 23). */
    lastRevivedAt: text("last_revived_at"),
  },
  // The one-live-attempt-per-task rule is a partial unique index (migration 19);
  // Drizzle cannot declare it, so it stays raw SQL only.
  (table) => [
    index("orchestration_attempts_task_idx").on(table.taskId),
    uniqueIndex("orchestration_attempts_task_number_idx").on(
      table.taskId,
      table.attemptNumber
    ),
  ]
);

/** Singleton row naming the current server boot's epoch; bumped on every startup. */
export const orchestrationRuntime = sqliteTable("orchestration_runtime", {
  singleton: integer("singleton").primaryKey(),
  runtimeEpoch: text("runtime_epoch").notNull(),
  startedAt: text("started_at").notNull(),
});

/** The result a completed task hands back: summary, output payload, and diff. */
export const orchestrationArtifacts = sqliteTable(
  "orchestration_artifacts",
  {
    id: text("id").primaryKey(),
    taskId: text("task_id")
      .notNull()
      .references(() => orchestrationTasks.id, { onDelete: "cascade" }),
    attemptId: text("attempt_id")
      .notNull()
      .references(() => orchestrationAttempts.id, { onDelete: "cascade" }),
    summary: text("summary").notNull(),
    outputJson: text("output_json"),
    commitSha: text("commit_sha"),
    changedFilesJson: text("changed_files_json").notNull().default("[]"),
    diffStatText: text("diff_stat_text"),
    createdAt: text("created_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
  },
  (table) => [index("orchestration_artifacts_task_idx").on(table.taskId)]
);

/**
 * Durable worker <-> leader / watchdog conversation. `generation` mirrors the
 * run's `consumer_generation` so a steer aimed at a dead consumer is dropped.
 */
export const orchestrationMessages = sqliteTable(
  "orchestration_messages",
  {
    id: text("id").primaryKey(),
    runId: text("run_id")
      .notNull()
      .references(() => orchestrationRuns.id, { onDelete: "cascade" }),
    taskId: text("task_id")
      .notNull()
      .references(() => orchestrationTasks.id, { onDelete: "cascade" }),
    attemptId: text("attempt_id"),
    sender: text("sender", {
      enum: ["worker", "leader", "watchdog"],
    }).notNull(),
    kind: text("kind", {
      enum: [
        "question",
        "stuck",
        "progress",
        "reply",
        "steer",
        "watchdog_alert",
      ],
    }).notNull(),
    body: text("body").notNull(),
    metadataJson: text("metadata_json"),
    deliveryState: text("delivery_state", {
      enum: ["pending", "delivered", "acknowledged"],
    })
      .notNull()
      .default("pending"),
    generation: integer("generation").notNull().default(1),
    createdAt: text("created_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
  },
  (table) => [
    index("orchestration_messages_run_idx").on(table.runId, table.createdAt),
  ]
);

/**
 * Idempotency ledger for orchestrator mutations: replaying a
 * `(scopeId, requestId)` pair returns the stored result instead of re-running
 * the command (worker retries, MCP reconnects, desktop double-submits).
 */
export const orchestrationMutationReceipts = sqliteTable(
  "orchestration_mutation_receipts",
  {
    scopeId: text("scope_id").notNull(),
    requestId: text("request_id").notNull(),
    commandType: text("command_type").notNull(),
    resultJson: text("result_json").notNull(),
    createdAt: text("created_at")
      .notNull()
      .default(sql`(CURRENT_TIMESTAMP)`),
  },
  (table) => [primaryKey({ columns: [table.scopeId, table.requestId] })]
);
