import { randomUUID } from "node:crypto";
import type { DatabaseSync } from "node:sqlite";

import { and, asc, desc, eq, inArray, like, sql } from "drizzle-orm";

import type { Db } from "../db/db.ts";
import {
  orchestrationArtifacts,
  orchestrationAttempts,
  orchestrationMessages,
  orchestrationMutationReceipts,
  orchestrationRuns,
  orchestrationRuntime,
  orchestrationTaskEdges,
  orchestrationTasks,
} from "../db/schema.ts";
import { logFor } from "../logging/logger.ts";
import type { ParkedReviewWorkspaceDto, TaskTodoItemDto } from "../protocol.ts";
import {
  beginLifecycleWriteTransaction,
  commitLifecycleWriteTransaction,
  LifecycleConflictError,
  rollbackLifecycleWriteTransaction,
  transitionAttempt,
  transitionTask,
} from "./lifecycle-transition.ts";
import { RESUMABLE_REVIEWS_SQL } from "./resumable-reviews.ts";

/**
 * SQLite-backed Phase 2 orchestration state: runs, task DAGs, worker attempts,
 * result artifacts, worker <-> leader messages, and the idempotency ledger.
 *
 * Every mutation runs inside one `BEGIN`/`COMMIT` on the shared connection, so
 * a scheduler crash can never leave a task `completed` without its artifact or
 * a dependency promoted before all of its upstream tasks finished.
 */

/** The Drizzle handle plus the raw connection explicit transactions need. */
export interface OrchestrationDb {
  readonly db: Db;
  readonly sqlite: DatabaseSync;
}

export type OrchestrationRunRow = typeof orchestrationRuns.$inferSelect;
export type OrchestrationTaskRow = typeof orchestrationTasks.$inferSelect;
export type OrchestrationEdgeRow = typeof orchestrationTaskEdges.$inferSelect;
export type OrchestrationAttemptRow = typeof orchestrationAttempts.$inferSelect;
export type OrchestrationArtifactRow =
  typeof orchestrationArtifacts.$inferSelect;
export type OrchestrationMessageRow = typeof orchestrationMessages.$inferSelect;

/** Row-derives unions so schema and store can never drift apart. */
export type OrchestrationMode = OrchestrationRunRow["mode"];
export type OrchestrationRunStatus = OrchestrationRunRow["status"];
export type OrchestrationTaskRole = OrchestrationTaskRow["role"];
export type OrchestrationTaskStatus = OrchestrationTaskRow["status"];
export type OrchestrationEdgeKind = OrchestrationEdgeRow["kind"];
export type OrchestrationAttemptStatus = OrchestrationAttemptRow["status"];
export type OrchestrationLiveness = OrchestrationAttemptRow["liveness"];
export type OrchestrationMessageSender = OrchestrationMessageRow["sender"];
export type OrchestrationMessageKind = OrchestrationMessageRow["kind"];
export type OrchestrationDeliveryState =
  OrchestrationMessageRow["deliveryState"];
export type OrchestrationFailedStage = NonNullable<
  OrchestrationAttemptRow["failedStage"]
>;

/** Run statuses that still accept scheduler work. */
export const SCHEDULABLE_RUN_STATUSES: readonly OrchestrationRunStatus[] = [
  "running",
  "paused",
  "integrating",
];

/** The Mission's current run, which is by definition still schedulable. */
const ACTIVE_RUN_STATUSES: readonly OrchestrationRunStatus[] =
  SCHEDULABLE_RUN_STATUSES;

/**
 * Attempt statuses that still hold a concurrency slot. A parked worker waits on
 * a Leader reply, so it does not consume a launch slot — capacity is about
 * harnesses that are working, not harnesses that still exist.
 */
export const RUNNING_ATTEMPT_STATUSES: readonly OrchestrationAttemptStatus[] = [
  "starting",
  "running",
];

/**
 * Attempt statuses with a harness still attached. Interrupted workers retain
 * their worktree and session, so they still own the task's one live slot.
 */
export const LIVE_ATTEMPT_STATUSES: readonly OrchestrationAttemptStatus[] = [
  "starting",
  "running",
  "parked",
  "interrupted",
];

/**
 * Attempt statuses a settlement may still close. Anything else is final, so a
 * repeated settlement reports the stored row instead of writing a second time.
 */
export const SETTLEABLE_ATTEMPT_STATUSES: readonly OrchestrationAttemptStatus[] =
  ["starting", "running", "parked", "interrupted"];

/**
 * Task statuses a failed attempt may reopen. `completed`, `integrating` and
 * `cancelled` are never reopened by a late failure.
 */
export const REOPENABLE_TASK_STATUSES: readonly OrchestrationTaskStatus[] = [
  "running",
  "parked",
];

/**
 * Attempt statuses `complete_task` may close. `starting` is included because a
 * fast worker can report before the dispatch stamp lands; everything settled is
 * refused with `LifecycleConflictError`.
 */
export const COMPLETABLE_ATTEMPT_STATUSES: readonly OrchestrationAttemptStatus[] =
  ["starting", "running", "parked"];

/** Newest messages returned by `getRunSnapshot` per run. */
const SNAPSHOT_MESSAGE_LIMIT = 50;

const nowIso = (): string => new Date().toISOString();

/** Narrows one stored **Todo** status to the three the protocol declares. */
const isTodoStatus = (value: unknown): value is TaskTodoItemDto["status"] =>
  value === "pending" || value === "in_progress" || value === "completed";

const transaction = <T>(sqlite: DatabaseSync, fn: () => T): T => {
  sqlite.exec("BEGIN");
  try {
    const result = fn();
    sqlite.exec("COMMIT");
    return result;
  } catch (error) {
    sqlite.exec("ROLLBACK");
    throw error;
  }
};

/**
 * Like `transaction`, but takes the write lock up front, so a claim's reads
 * (capacity, live attempt, task status) cannot be invalidated by a sibling
 * writer landing between them and the insert.
 */
const transactionImmediate = <T>(sqlite: DatabaseSync, fn: () => T): T => {
  sqlite.exec("BEGIN IMMEDIATE");
  try {
    const result = fn();
    sqlite.exec("COMMIT");
    return result;
  } catch (error) {
    sqlite.exec("ROLLBACK");
    throw error;
  }
};

/**
 * The Contract Freeze file list a run carries, decoded from
 * `contractFilesJson`; `[]` when the run froze no contracts.
 */
export const contractFilesOf = (
  run: OrchestrationRunRow
): readonly string[] => {
  if (run.contractFilesJson === null) {
    return [];
  }
  try {
    const parsed: unknown = JSON.parse(run.contractFilesJson);
    if (!Array.isArray(parsed)) {
      return [];
    }
    return parsed.filter((entry): entry is string => typeof entry === "string");
  } catch {
    return [];
  }
};

/**
 * The ordered **Todos** a task carries, decoded from `todosJson`; `[]` when the
 * slice was authored without a checklist or the stored JSON is unreadable.
 */
export const todosOfTask = (
  task: OrchestrationTaskRow
): readonly TaskTodoItemDto[] => {
  let parsed: unknown;
  try {
    parsed = JSON.parse(task.todosJson);
  } catch {
    return [];
  }
  if (!Array.isArray(parsed)) {
    return [];
  }
  const todos: TaskTodoItemDto[] = [];
  for (const entry of parsed) {
    if (typeof entry !== "object" || entry === null) {
      continue;
    }
    const { content, status } = entry as Record<string, unknown>;
    if (typeof content !== "string" || !isTodoStatus(status)) {
      continue;
    }
    todos.push({ content, status });
  }
  return todos;
};

/** Encodes a task's **Todos** for `orchestration_tasks.todos_json`. */
export const encodeTodos = (todos: readonly TaskTodoItemDto[]): string =>
  JSON.stringify(
    todos.map((todo) => ({ content: todo.content, status: todo.status }))
  );

/** Seeds a fresh checklist from the authored **Todo** strings, all `pending`. */
export const seedTodosJson = (todos: readonly string[] | undefined): string =>
  encodeTodos(
    (todos ?? [])
      .map((todo) => todo.trim())
      .filter((todo) => todo.length > 0)
      .map((content) => ({ content, status: "pending" as const }))
  );

/** One node of the graph a caller wants persisted. */
export interface OrchestrationTaskInput {
  readonly key: string;
  readonly title: string;
  readonly description: string;
  readonly role: OrchestrationTaskRole;
  /** Repo-relative paths this task owns; overlapping sets are a spec error. */
  readonly ownedPaths?: readonly string[];
  /** Ordered **Todo** steps the worker checklist is seeded from. */
  readonly todos?: readonly string[];
  readonly outputSchemaJson?: string | null;
  readonly maxRetries?: number;
  readonly harnessId?: string | null;
}

/** A dependency between two task keys of the same run. */
export interface OrchestrationEdgeInput {
  readonly fromKey: string;
  readonly toKey: string;
  readonly kind?: OrchestrationEdgeKind;
}

export interface CreateRunWithGraphInput {
  readonly missionWorkspaceId: string;
  readonly mode: OrchestrationMode;
  readonly baseCommitSha?: string | null;
  /** Contract Freeze prose the Leader froze on the Mission branch. */
  readonly contractSummary?: string | null;
  /** Repo-relative contract files frozen on the Mission branch. */
  readonly contractFiles?: readonly string[];
  readonly maxConcurrent?: number;
  readonly maxDepth?: number;
  readonly tasks: readonly OrchestrationTaskInput[];
  readonly edges?: readonly OrchestrationEdgeInput[];
}

export interface CreatedRunGraph {
  readonly run: OrchestrationRunRow;
  readonly taskIds: ReadonlyMap<string, string>;
}

/** Everything the Orchestrator tab needs to render one run. */
export interface OrchestrationRunSnapshot {
  readonly run: OrchestrationRunRow;
  readonly tasks: readonly OrchestrationTaskRow[];
  readonly edges: readonly OrchestrationEdgeRow[];
  readonly attempts: readonly OrchestrationAttemptRow[];
  readonly artifacts: readonly OrchestrationArtifactRow[];
  readonly messages: readonly OrchestrationMessageRow[];
}

/** Everything a scheduler needs once a launch claim commits. */
export interface LaunchClaim {
  readonly attempt: OrchestrationAttemptRow;
  readonly task: OrchestrationTaskRow;
}

/** Why a launch claim was denied; every case is truthful enough to report. */
export type ClaimRefused =
  | { readonly refused: "run_not_schedulable" }
  | { readonly refused: "task_not_ready" }
  | {
      readonly refused: "task_has_live_attempt";
      readonly liveAttemptId: string;
    }
  | {
      readonly refused: "capacity";
      readonly running: number;
      readonly maxConcurrent: number;
    };

export interface ClaimTaskForLaunchInput {
  readonly runId: string;
  readonly taskId: string;
  readonly workerWorkspaceId: string;
  readonly branch: string;
  readonly worktreePath: string;
}

export interface RecordAttemptStartInput {
  readonly taskId: string;
  readonly workerWorkspaceId: string;
  readonly branch: string;
  readonly worktreePath: string;
  /** Defaults to one past the task's existing attempts. */
  readonly attemptNumber?: number;
  /**
   * Boot epoch that owns this attempt. Defaults to the stamped runtime epoch, so
   * a repair attempt is not mistaken for a stale-epoch leftover by recovery.
   */
  readonly runtimeEpoch?: string | null;
}

export interface RecordAttemptFailureInput {
  readonly attemptId: string;
  readonly failedStage: OrchestrationFailedStage;
  readonly lastError?: string | null;
}

export interface AttemptFailureOutcome {
  readonly attempt: OrchestrationAttemptRow;
  readonly task: OrchestrationTaskRow;
  /** True when this failure exhausted `maxRetries` and parked the task. */
  readonly circuitBroken: boolean;
  /**
   * True when the attempt was already terminal, so this call wrote nothing.
   * Callers skip their escalation on it: a settlement that lost a race must not
   * wake the Leader a second time for the same death.
   */
  readonly alreadySettled?: boolean | undefined;
}

/** What a dispatch stamp did; see `OrchestrationStore.markAttemptDispatched`. */
export type DispatchOutcome =
  | { readonly applied: true }
  | { readonly reason: "settled" | "not_starting" };

/** One attempt's worktree bookkeeping, as the sweeper reads it. */
export interface AttemptWorktreeRow {
  readonly id: string;
  readonly status: OrchestrationAttemptStatus;
  readonly worktreePath: string;
  readonly worktreeReleased: number;
}

export interface CompleteTaskInput {
  readonly taskId: string;
  readonly attemptId: string;
  readonly summary: string;
  readonly outputJson?: string | null;
  readonly commitSha?: string | null;
  readonly changedFiles?: readonly string[];
  readonly diffStatText?: string | null;
}

export interface CompleteTaskOutcome {
  readonly artifact: OrchestrationArtifactRow;
  readonly task: OrchestrationTaskRow;
  /** Downstream tasks flipped to `ready` because every upstream finished. */
  readonly promotedTaskIds: readonly string[];
}

export interface RecordMessageInput {
  readonly runId: string;
  readonly taskId: string;
  readonly attemptId?: string | null;
  readonly sender: OrchestrationMessageSender;
  readonly kind: OrchestrationMessageKind;
  readonly body: string;
  readonly metadataJson?: string | null;
  readonly generation?: number;
  /** Defaults to `delivered`; only a wake brief starts `pending`. */
  readonly deliveryState?: OrchestrationDeliveryState;
}

/**
 * Marker on a Leader brief row: `listPendingWakes` uses it to distinguish a
 * wake (undelivered until the Leader's turn starts) from the progress notes the
 * scheduler writes for the same run.
 */
const WAKE_METADATA_JSON = `{"wake":true}`;
const WAKE_METADATA_LIKE = `%${WAKE_METADATA_JSON}%`;

export interface RecordPendingWakeInput {
  readonly runId: string;
  readonly taskId: string;
  readonly attemptId?: string | null;
  readonly body: string;
  readonly generation: number;
}

export interface IdempotentReceiptInput {
  readonly scopeId: string;
  readonly requestId: string;
  readonly commandType: string;
}

/** Key of one receipt row: the ledger is unique on this pair. */
export interface ReceiptKeyInput {
  readonly scopeId: string;
  readonly requestId: string;
}

/** One stored receipt: the JSON result the first call produced. */
export interface ReceiptSnapshot {
  readonly resultJson: string;
}

export interface RecordReceiptInput extends ReceiptKeyInput {
  readonly commandType: string;
  readonly resultJson: string;
}

export class OrchestrationStore {
  private readonly db: Db;
  private readonly sqlite: DatabaseSync;

  constructor(deps: OrchestrationDb) {
    this.db = deps.db;
    this.sqlite = deps.sqlite;
  }

  /**
   * Inserts the run, its tasks, and its edges atomically. Root tasks
   * (`in-degree === 0`) start `ready`; every other task waits `pending` for
   * `completeTaskAndPromote` to release it.
   */
  createRunWithGraph(input: CreateRunWithGraphInput): CreatedRunGraph {
    const edges = input.edges ?? [];
    const keys = new Set(input.tasks.map((task) => task.key));
    for (const edge of edges) {
      if (!(keys.has(edge.fromKey) && keys.has(edge.toKey))) {
        throw new Error(
          `edge ${edge.fromKey} -> ${edge.toKey} references a task outside this run's graph`
        );
      }
    }

    return transaction(this.sqlite, (): CreatedRunGraph => {
      const createdAt = nowIso();
      const inDegrees = new Map<string, number>();
      for (const task of input.tasks) {
        inDegrees.set(task.key, 0);
      }
      for (const edge of edges) {
        inDegrees.set(edge.toKey, (inDegrees.get(edge.toKey) ?? 0) + 1);
      }

      const run: OrchestrationRunRow = {
        baseCommitSha: input.baseCommitSha ?? null,
        completedAt: null,
        consumerGeneration: 1,
        contractFilesJson:
          input.contractFiles === undefined
            ? null
            : JSON.stringify(input.contractFiles),
        contractSummary: input.contractSummary ?? null,
        createdAt,
        id: randomUUID(),
        maxConcurrent: input.maxConcurrent ?? 4,
        maxDepth: input.maxDepth ?? 2,
        missionWorkspaceId: input.missionWorkspaceId,
        mode: input.mode,
        status: "running",
      };
      this.db.insert(orchestrationRuns).values(run).run();

      const taskIds = new Map<string, string>();
      for (const task of input.tasks) {
        if (taskIds.has(task.key)) {
          throw new Error(`duplicate task key in graph: ${task.key}`);
        }
        const taskId = randomUUID();
        taskIds.set(task.key, taskId);
        const isRoot = (inDegrees.get(task.key) ?? 0) === 0;
        this.db
          .insert(orchestrationTasks)
          .values({
            createdAt,
            description: task.description,
            failureCount: 0,
            harnessId: task.harnessId ?? null,
            id: taskId,
            key: task.key,
            maxRetries: task.maxRetries ?? 2,
            outputSchemaJson: task.outputSchemaJson ?? null,
            ownedPathsJson: JSON.stringify(task.ownedPaths ?? []),
            resultArtifactId: null,
            role: task.role,
            runId: run.id,
            status: isRoot ? "ready" : "pending",
            title: task.title,
            todosJson: seedTodosJson(task.todos),
            updatedAt: createdAt,
          })
          .run();
      }

      for (const edge of edges) {
        const fromTaskId = taskIds.get(edge.fromKey);
        const toTaskId = taskIds.get(edge.toKey);
        if (fromTaskId === undefined || toTaskId === undefined) {
          throw new Error(
            `edge ${edge.fromKey} -> ${edge.toKey} lost its task id`
          );
        }
        this.db
          .insert(orchestrationTaskEdges)
          .values({
            fromTaskId,
            kind: edge.kind ?? "depends_on",
            runId: run.id,
            toTaskId,
          })
          .run();
      }

      return { run, taskIds };
    });
  }

  /** The run a Mission is currently driving, newest first. */
  getActiveRun(missionWorkspaceId: string): OrchestrationRunRow | null {
    const row = this.db
      .select()
      .from(orchestrationRuns)
      .where(
        and(
          eq(orchestrationRuns.missionWorkspaceId, missionWorkspaceId),
          inArray(orchestrationRuns.status, [...ACTIVE_RUN_STATUSES])
        )
      )
      .orderBy(desc(orchestrationRuns.createdAt))
      .get();
    return row ?? null;
  }

  /**
   * The Mission's newest `failed` run, if any. The run-status repair closes a
   * run as `failed` while its escalation brief may still be queued, and the
   * Leader's decision ("Retry failed") is what revives the run, so a `failed`
   * run's briefs stay deliverable.
   */
  getRevivableRun(missionWorkspaceId: string): OrchestrationRunRow | null {
    const row = this.db
      .select()
      .from(orchestrationRuns)
      .where(
        and(
          eq(orchestrationRuns.missionWorkspaceId, missionWorkspaceId),
          eq(orchestrationRuns.status, "failed")
        )
      )
      .orderBy(desc(orchestrationRuns.createdAt))
      .get();
    return row ?? null;
  }

  /** Full DB-backed projection of one run, or null when it does not exist. */
  getRunSnapshot(runId: string): OrchestrationRunSnapshot | null {
    const run = this.db
      .select()
      .from(orchestrationRuns)
      .where(eq(orchestrationRuns.id, runId))
      .get();
    if (run === undefined) {
      return null;
    }
    const taskIds = this.db
      .select({ id: orchestrationTasks.id })
      .from(orchestrationTasks)
      .where(eq(orchestrationTasks.runId, runId))
      .all()
      .map((task) => task.id);
    const newestFirst = this.db
      .select()
      .from(orchestrationMessages)
      .where(eq(orchestrationMessages.runId, runId))
      .orderBy(desc(orchestrationMessages.createdAt))
      .limit(SNAPSHOT_MESSAGE_LIMIT)
      .all();
    const attempts =
      taskIds.length === 0
        ? []
        : this.db
            .select()
            .from(orchestrationAttempts)
            .where(inArray(orchestrationAttempts.taskId, taskIds))
            .orderBy(asc(orchestrationAttempts.startedAt))
            .all();
    const artifacts =
      taskIds.length === 0
        ? []
        : this.db
            .select()
            .from(orchestrationArtifacts)
            .where(inArray(orchestrationArtifacts.taskId, taskIds))
            .orderBy(asc(orchestrationArtifacts.createdAt))
            .all();
    return {
      artifacts,
      attempts,
      edges: this.db
        .select()
        .from(orchestrationTaskEdges)
        .where(eq(orchestrationTaskEdges.runId, runId))
        .all(),
      messages: [...newestFirst].reverse(),
      run,
      tasks: this.db
        .select()
        .from(orchestrationTasks)
        .where(eq(orchestrationTasks.runId, runId))
        .orderBy(asc(orchestrationTasks.createdAt), asc(orchestrationTasks.key))
        .all(),
    };
  }

  /** Tasks the scheduler may spawn right now, oldest first. */
  /**
   * Tasks that can launch right now: `ready` **and** with every upstream task
   * already `completed`. Promotion normally only flips downstream tasks once
   * their edges are done, but an explicit retry can mark a blocked task `ready`,
   * and launching it early would run work against a slice that does not exist.
   */
  listReadyTasks(runId: string): readonly OrchestrationTaskRow[] {
    return this.db
      .select()
      .from(orchestrationTasks)
      .where(
        and(
          eq(orchestrationTasks.runId, runId),
          eq(orchestrationTasks.status, "ready"),
          sql`NOT EXISTS (
            SELECT 1 FROM orchestration_task_edges AS edge
              JOIN orchestration_tasks AS upstream ON upstream.id = edge.from_task_id
             WHERE edge.to_task_id = ${orchestrationTasks.id}
               AND upstream.status <> 'completed'
          )`
        )
      )
      .orderBy(asc(orchestrationTasks.createdAt), asc(orchestrationTasks.key))
      .all();
  }

  /** Live worker sessions for a run, used to enforce `maxConcurrent`. */
  countRunningAttempts(runId: string): number {
    const row = this.db
      .select({ count: sql<number>`count(*)` })
      .from(orchestrationAttempts)
      .innerJoin(
        orchestrationTasks,
        eq(orchestrationTasks.id, orchestrationAttempts.taskId)
      )
      .where(
        and(
          eq(orchestrationTasks.runId, runId),
          inArray(orchestrationAttempts.status, [...RUNNING_ATTEMPT_STATUSES])
        )
      )
      .get();
    return Number(row?.count ?? 0);
  }

  /**
   * The attempt number a fresh claim for this task takes. `max + 1`, not
   * `count + 1`: a task whose numbers were renumbered by an older migration
   * holds gaps, and `count + 1` would collide with a stored number.
   */
  nextAttemptNumber(taskId: string): number {
    const highest =
      this.db
        .select({
          max: sql<number | null>`max(${orchestrationAttempts.attemptNumber})`,
        })
        .from(orchestrationAttempts)
        .where(eq(orchestrationAttempts.taskId, taskId))
        .get()?.max ?? 0;
    return Number(highest) + 1;
  }

  /**
   * Claims one launch in a single `BEGIN IMMEDIATE` transaction: the run must
   * still be schedulable, a concurrency slot must be free, the task must have
   * no live attempt and still be `ready`, and the attempt number is computed
   * here — not by the caller — so two schedulers can never mint the same one.
   * The task flips `ready -> running` through the guarded transition, so a
   * claim that loses a race refuses instead of overwriting a live worker.
   */
  claimTaskForLaunch(
    input: ClaimTaskForLaunchInput
  ): ClaimRefused | LaunchClaim {
    return transactionImmediate(this.sqlite, (): ClaimRefused | LaunchClaim => {
      const run = this.db
        .select()
        .from(orchestrationRuns)
        .where(eq(orchestrationRuns.id, input.runId))
        .get();
      if (run === undefined || !SCHEDULABLE_RUN_STATUSES.includes(run.status)) {
        return { refused: "run_not_schedulable" };
      }
      const running = this.countRunningAttempts(run.id);
      if (running >= run.maxConcurrent) {
        return {
          maxConcurrent: run.maxConcurrent,
          refused: "capacity",
          running,
        };
      }
      const live = this.liveAttemptForTask(input.taskId);
      if (live !== null) {
        return { liveAttemptId: live.id, refused: "task_has_live_attempt" };
      }
      const task = this.requireTask(input.taskId);
      if (task.status !== "ready") {
        return { refused: "task_not_ready" };
      }
      const startedAt = nowIso();
      const attempt: OrchestrationAttemptRow = {
        attemptNumber: this.nextAttemptNumber(task.id),
        branch: input.branch,
        endedAt: null,
        failedStage: null,
        heartbeatAt: null,
        id: randomUUID(),
        integrationStartedAt: null,
        lastError: null,
        lastRevivedAt: null,
        liveness: "live",
        runtimeEpoch: this.currentRuntimeEpoch(),
        revivalCount: 0,
        startedAt,
        status: "starting",
        taskId: task.id,
        updatedAt: startedAt,
        workerWorkspaceId: input.workerWorkspaceId,
        worktreePath: input.worktreePath,
        worktreeReleased: 0,
      };
      this.db.insert(orchestrationAttempts).values(attempt).run();
      transitionTask(this.sqlite, {
        from: "ready",
        id: task.id,
        projection: { updated_at: startedAt },
        to: "running",
      });
      return { attempt, task: this.requireTask(task.id) };
    });
  }

  /** Records the current boot's epoch; attempts from older epochs are stale. */
  stampRuntimeEpoch(epoch: string): void {
    transactionImmediate(this.sqlite, (): void => {
      this.db
        .insert(orchestrationRuntime)
        .values({ runtimeEpoch: epoch, singleton: 1, startedAt: nowIso() })
        .onConflictDoUpdate({
          set: { runtimeEpoch: epoch },
          target: orchestrationRuntime.singleton,
        })
        .run();
    });
  }

  /** The epoch stamped at boot, or null before the first stamp. */
  currentRuntimeEpoch(): string | null {
    const row = this.db
      .select()
      .from(orchestrationRuntime)
      .where(eq(orchestrationRuntime.singleton, 1))
      .get();
    return row?.runtimeEpoch ?? null;
  }

  /** The current boot's epoch, or an error before the first stamp. */
  getRuntimeEpoch(): string {
    const epoch = this.currentRuntimeEpoch();
    if (epoch === null) {
      throw new Error("runtime epoch has not been stamped");
    }
    return epoch;
  }

  /** Parks a non-terminal run after startup recovery found stale attempts. */
  markRunInterrupted(runId: string): void {
    transactionImmediate(this.sqlite, (): void => {
      const result = this.sqlite
        .prepare(
          `UPDATE orchestration_runs SET status = 'interrupted'
            WHERE id = ? AND status IN ('running', 'paused', 'integrating')`
        )
        .run(runId);
      if (Number(result.changes) !== 1) {
        throw new LifecycleConflictError(
          `run ${runId} cannot be marked interrupted.`
        );
      }
    });
  }

  /** Preserves a stale attempt and its worktree for an explicit human resume. */
  markAttemptInterrupted(attemptId: string, lastError: string): void {
    const write = beginLifecycleWriteTransaction(
      this.sqlite,
      "mark_attempt_interrupted"
    );
    try {
      const timestamp = nowIso();
      transitionAttempt(this.sqlite, {
        from: ["starting", "running", "parked"],
        id: attemptId,
        projection: {
          ended_at: null,
          heartbeat_at: null,
          last_error: lastError,
          liveness: "unverifiable",
          updated_at: timestamp,
        },
        to: "interrupted",
      });
      commitLifecycleWriteTransaction(this.sqlite, write);
    } catch (error) {
      rollbackLifecycleWriteTransaction(this.sqlite, write);
      throw error;
    }
  }

  /** Interrupted attempts of one run, oldest first. */
  listInterruptedAttempts(runId: string): OrchestrationAttemptRow[] {
    return this.db
      .select({ attempt: orchestrationAttempts })
      .from(orchestrationAttempts)
      .innerJoin(
        orchestrationTasks,
        eq(orchestrationTasks.id, orchestrationAttempts.taskId)
      )
      .where(
        and(
          eq(orchestrationTasks.runId, runId),
          eq(orchestrationAttempts.status, "interrupted")
        )
      )
      .orderBy(
        asc(orchestrationAttempts.startedAt),
        asc(orchestrationAttempts.attemptNumber)
      )
      .all()
      .map((row) => row.attempt);
  }

  /** Compare-and-set revival of the same attempt, workspace, and worktree. */
  reviveAttemptInPlace(input: {
    readonly attemptId: string;
    readonly runtimeEpoch: string;
    readonly to: "starting" | "running" | "parked";
  }): {
    readonly attempt: OrchestrationAttemptRow;
    readonly task: OrchestrationTaskRow;
  } {
    const write = beginLifecycleWriteTransaction(this.sqlite, "revive_attempt");
    try {
      const attempt = this.requireAttempt(input.attemptId);
      const task = this.requireTask(attempt.taskId);
      const timestamp = nowIso();
      transitionAttempt(this.sqlite, {
        from: "interrupted",
        id: attempt.id,
        projection: {
          ended_at: null,
          failed_stage: null,
          heartbeat_at: timestamp,
          last_error: null,
          last_revived_at: timestamp,
          liveness: "live",
          revival_count: attempt.revivalCount + 1,
          runtime_epoch: input.runtimeEpoch,
          updated_at: timestamp,
        },
        to: input.to,
      });
      transitionTask(this.sqlite, {
        from: ["running", "parked"],
        id: task.id,
        projection: { updated_at: timestamp },
        to: input.to === "parked" ? "parked" : "running",
      });
      const outcome = {
        attempt: this.requireAttempt(attempt.id),
        task: this.requireTask(task.id),
      };
      commitLifecycleWriteTransaction(this.sqlite, write);
      return outcome;
    } catch (error) {
      rollbackLifecycleWriteTransaction(this.sqlite, write);
      throw error;
    }
  }

  /**
   * The task's live attempt (`starting`/`running`/`parked`), if a worker still
   * holds it. A parked worker is live: retrying its task would attach a second
   * harness to the same slice.
   */
  liveAttemptForTask(taskId: string): OrchestrationAttemptRow | null {
    return (
      this.db
        .select()
        .from(orchestrationAttempts)
        .where(
          and(
            eq(orchestrationAttempts.taskId, taskId),
            inArray(orchestrationAttempts.status, [...LIVE_ATTEMPT_STATUSES])
          )
        )
        .get() ?? null
    );
  }

  /** Records a worker spawn and marks its task `running`. */
  recordAttemptStart(input: RecordAttemptStartInput): OrchestrationAttemptRow {
    return transaction(this.sqlite, (): OrchestrationAttemptRow => {
      const task = this.requireTask(input.taskId);
      const attemptNumber =
        input.attemptNumber ??
        this.db
          .select({ count: sql<number>`count(*)` })
          .from(orchestrationAttempts)
          .where(eq(orchestrationAttempts.taskId, task.id))
          .get()?.count ??
        0;
      const attempt: OrchestrationAttemptRow = {
        attemptNumber: Number(attemptNumber),
        branch: input.branch,
        endedAt: null,
        failedStage: null,
        heartbeatAt: null,
        id: randomUUID(),
        integrationStartedAt: null,
        lastError: null,
        lastRevivedAt: null,
        liveness: "live",
        runtimeEpoch: input.runtimeEpoch ?? this.currentRuntimeEpoch(),
        revivalCount: 0,
        startedAt: nowIso(),
        status: "starting",
        taskId: task.id,
        updatedAt: null,
        workerWorkspaceId: input.workerWorkspaceId,
        worktreePath: input.worktreePath,
        worktreeReleased: 0,
      };
      this.db.insert(orchestrationAttempts).values(attempt).run();
      this.db
        .update(orchestrationTasks)
        .set({ status: "running", updatedAt: nowIso() })
        .where(eq(orchestrationTasks.id, task.id))
        .run();
      return attempt;
    });
  }

  /**
   * Closes a failed attempt under a compare-and-set guard. The attempt must
   * still be live (`starting|running|parked`); an already terminal attempt is
   * reported as-is without a write, so a settlement that runs twice — a raced
   * turn-end plus a watchdog, say — is idempotent instead of corrupting.
   *
   * The task only moves when this was its **only** live attempt and the task is
   * still in flight (`running|parked`): it returns to `ready` for another
   * worker or, once `failureCount` reaches `maxRetries`, trips the circuit
   * breaker (attempt `circuit_broken`, task `failed`). A late failure can never
   * reopen a `completed`, `integrating` or `cancelled` task, and a surplus
   * duplicate's death can never disturb a task that still has a live worker.
   */
  recordAttemptFailure(
    input: RecordAttemptFailureInput
  ): AttemptFailureOutcome {
    const write = beginLifecycleWriteTransaction(
      this.sqlite,
      "settle_attempt_failure"
    );
    try {
      const outcome = this.settleAttemptFailure(input);
      commitLifecycleWriteTransaction(this.sqlite, write);
      return outcome;
    } catch (error) {
      rollbackLifecycleWriteTransaction(this.sqlite, write);
      throw error;
    }
  }

  /**
   * A live attempt becomes `running` once the worker's ACP turn is dispatched.
   * That is a `starting` launch, and also a `parked` worker whose queued reply
   * just drained: in both cases a real turn exists now, and the row — plus its
   * task, when it was parked — must say so.
   *
   * Guarded so a dispatch that lost its claim — or a settled attempt — is never
   * resurrected. A refusal is discriminated because the two cases mean opposite
   * things to the caller: `settled` is a launch that lost its attempt to a
   * settlement race (worth a durable note), `not_starting` is a second turn for
   * an attempt that is already dispatched (benign).
   */
  markAttemptDispatched(attemptId: string): DispatchOutcome {
    const stored = this.db
      .select({
        status: orchestrationAttempts.status,
        taskId: orchestrationAttempts.taskId,
      })
      .from(orchestrationAttempts)
      .where(eq(orchestrationAttempts.id, attemptId))
      .get();
    if (stored === undefined) {
      return { reason: "settled" };
    }
    if (!LIVE_ATTEMPT_STATUSES.includes(stored.status)) {
      // A row still live simply was not dispatchable any more; anything
      // terminal lost the attempt.
      return SETTLEABLE_ATTEMPT_STATUSES.includes(stored.status)
        ? { reason: "not_starting" }
        : { reason: "settled" };
    }
    const stampedAt = nowIso();
    const write = beginLifecycleWriteTransaction(
      this.sqlite,
      "mark_attempt_dispatched"
    );
    try {
      transitionAttempt(this.sqlite, {
        from: stored.status,
        id: attemptId,
        projection: { heartbeat_at: null, updated_at: stampedAt },
        to: "running",
      });
      if (stored.status === "parked") {
        // The reply that unparks a worker is what makes its task run again.
        transitionTask(this.sqlite, {
          from: "parked",
          id: stored.taskId,
          projection: { updated_at: stampedAt },
          to: "running",
        });
      }
      commitLifecycleWriteTransaction(this.sqlite, write);
      return { applied: true };
    } catch (error) {
      rollbackLifecycleWriteTransaction(this.sqlite, write);
      if (error instanceof LifecycleConflictError) {
        // A settlement won the race between the read and the write.
        return { reason: "not_starting" };
      }
      throw error;
    }
  }

  /**
   * Marks a live attempt as recently active. Guarded to `starting|running` so
   * output that arrives after a settlement never revives a dead attempt.
   */
  touchAttemptHeartbeat(attemptId: string): void {
    const timestamp = nowIso();
    this.sqlite
      .prepare(
        `UPDATE orchestration_attempts
            SET heartbeat_at = ?, updated_at = ?
          WHERE id = ? AND status IN ('starting', 'running')`
      )
      .run(timestamp, timestamp, attemptId);
  }

  /** Every attempt that still holds a worker slot (`starting`/`running`). */
  listLiveAttempts(): OrchestrationAttemptRow[] {
    return this.db
      .select()
      .from(orchestrationAttempts)
      .where(
        inArray(orchestrationAttempts.status, [...RUNNING_ATTEMPT_STATUSES])
      )
      .all();
  }

  /** Every attempt's worktree bookkeeping, for the orphan sweeper. */
  listAttemptWorktrees(): AttemptWorktreeRow[] {
    return this.db
      .select({
        id: orchestrationAttempts.id,
        status: orchestrationAttempts.status,
        worktreePath: orchestrationAttempts.worktreePath,
        worktreeReleased: orchestrationAttempts.worktreeReleased,
      })
      .from(orchestrationAttempts)
      .orderBy(asc(orchestrationAttempts.attemptNumber))
      .all();
  }

  /**
   * Records that the sweeper removed an attempt's worktree, so a later sweep
   * never re-runs the removal. Guarded to unreleased rows: a second sweep of
   * the same attempt is a no-op.
   */
  markAttemptWorktreeReleased(attemptId: string): void {
    this.db
      .update(orchestrationAttempts)
      .set({ worktreeReleased: 1 })
      .where(
        and(
          eq(orchestrationAttempts.id, attemptId),
          eq(orchestrationAttempts.worktreeReleased, 0)
        )
      )
      .run();
  }

  /**
   * Records that this attempt's branch is being merged into the Mission
   * branch. The merge itself cannot join the settlement transaction, so the
   * marker is what lets boot recovery ask git whether the merge already landed.
   */
  markAttemptIntegrationStarted(attemptId: string): void {
    this.db
      .update(orchestrationAttempts)
      .set({ integrationStartedAt: nowIso() })
      .where(eq(orchestrationAttempts.id, attemptId))
      .run();
  }

  /** Clears the in-flight merge marker once the settlement landed. */
  clearAttemptIntegrationStarted(attemptId: string): void {
    this.db
      .update(orchestrationAttempts)
      .set({ integrationStartedAt: null })
      .where(eq(orchestrationAttempts.id, attemptId))
      .run();
  }

  /**
   * Closes a live attempt as `cancelled` — a restart or a human cancel, never a
   * worker defect — and re-arms its task for a fresh worker when it was the
   * task's last live attempt. No failure credit and no circuit-breaker scar:
   * the worker did nothing wrong.
   */
  settleAttemptCancelled(input: {
    readonly attemptId: string;
    readonly lastError: string;
  }): AttemptFailureOutcome {
    const write = beginLifecycleWriteTransaction(
      this.sqlite,
      "settle_attempt_cancelled"
    );
    try {
      const attempt = this.requireAttempt(input.attemptId);
      if (!SETTLEABLE_ATTEMPT_STATUSES.includes(attempt.status)) {
        const settled = {
          alreadySettled: true,
          attempt,
          circuitBroken: false,
          task: this.requireTask(attempt.taskId),
        };
        commitLifecycleWriteTransaction(this.sqlite, write);
        return settled;
      }
      const endedAt = nowIso();
      transitionAttempt(this.sqlite, {
        from: [...SETTLEABLE_ATTEMPT_STATUSES],
        id: attempt.id,
        projection: {
          ended_at: endedAt,
          failed_stage: "execution",
          last_error: input.lastError,
          liveness: "exited",
          updated_at: endedAt,
        },
        to: "cancelled",
      });
      const settledAttempt = this.requireAttempt(attempt.id);
      const task = this.requireTask(attempt.taskId);
      if (this.countLiveAttemptsForTask(task.id) > 0) {
        commitLifecycleWriteTransaction(this.sqlite, write);
        return { attempt: settledAttempt, circuitBroken: false, task };
      }
      if (REOPENABLE_TASK_STATUSES.includes(task.status)) {
        transitionTask(this.sqlite, {
          from: [...REOPENABLE_TASK_STATUSES],
          id: task.id,
          projection: { updated_at: endedAt },
          to: "ready",
        });
      }
      const outcome = {
        attempt: settledAttempt,
        circuitBroken: false,
        task: this.requireTask(task.id),
      };
      commitLifecycleWriteTransaction(this.sqlite, write);
      return outcome;
    } catch (error) {
      rollbackLifecycleWriteTransaction(this.sqlite, write);
      throw error;
    }
  }

  /**
   * Stores the task's artifact, completes it (and its attempt), then promotes
   * every downstream task whose incoming edges are all `completed`.
   *
   * The attempt settles first under a compare-and-set: only an attempt that has
   * not settled yet (`starting|running|parked`) can be completed, so a
   * duplicate or late `complete_task` for an already settled attempt throws
   * `LifecycleConflictError` and writes no second artifact.
   */
  completeTaskAndPromote(input: CompleteTaskInput): CompleteTaskOutcome {
    const write = beginLifecycleWriteTransaction(this.sqlite, "complete_task");
    try {
      const outcome = this.completeSettledTask(input);
      commitLifecycleWriteTransaction(this.sqlite, write);
      return outcome;
    } catch (error) {
      rollbackLifecycleWriteTransaction(this.sqlite, write);
      throw error;
    }
  }

  /** Completed work stays completed; only its undelivered review is held at restart. */
  parkPendingReviews(runId: string | null = null): void {
    const parked = this.sqlite
      .prepare(`UPDATE orchestration_runs SET status = 'interrupted'
      WHERE status = 'completed' AND (? IS NULL OR id = ?) AND id IN (
        SELECT run_id FROM orchestration_review_handoffs WHERE state = 'pending'
      ) RETURNING id, mission_workspace_id`)
      .all(runId, runId);
    for (const row of parked) {
      logFor("dag-scheduler").info({
        event: "review.awaiting_resume",
        missionWorkspaceId: row.mission_workspace_id,
        runId: row.id,
      });
    }
  }

  releaseParkedReview(runId: string): boolean {
    const result = this.sqlite
      .prepare(`UPDATE orchestration_runs SET status = 'completed'
      WHERE id = ? AND status = 'interrupted' AND completed_at IS NOT NULL AND EXISTS (
        SELECT 1 FROM orchestration_review_handoffs WHERE run_id = ? AND state = 'pending'
      )`)
      .run(runId, runId);
    return Number(result.changes) === 1;
  }

  parkedReviewWorkspaces(): ParkedReviewWorkspaceDto[] {
    const rows = this.sqlite
      .prepare(`SELECT w.id, w.name
      FROM orchestration_review_handoffs h
      JOIN orchestration_runs r ON r.id = h.run_id
      JOIN workspaces w ON w.id = r.mission_workspace_id
      WHERE h.state = 'pending' AND r.status = 'interrupted'
        AND w.kind = 'mission' AND w.phase = 'build' AND w.status = 'in_progress'
        AND r.id = (SELECT id FROM orchestration_runs WHERE mission_workspace_id = w.id
                    ORDER BY created_at DESC, rowid DESC LIMIT 1)`)
      .all();
    return rows.map((row) => ({
      workspaceId: String(row.id),
      workspaceName: String(row.name),
      turnId: null,
    }));
  }

  interruptedReview(
    workspaceId: string,
    turnId?: string
  ): {
    prompt: string;
    runId: string | undefined;
  } | null {
    const row = this.sqlite
      .prepare(`SELECT run_id, first_prompt FROM (${RESUMABLE_REVIEWS_SQL})
      WHERE workspace_id = ? AND (? IS NULL OR turn_id = ?)`)
      .get(workspaceId, turnId ?? null, turnId ?? null);
    return row === undefined
      ? null
      : {
          prompt: String(row.first_prompt),
          runId: row.run_id === null ? undefined : String(row.run_id),
        };
  }

  pendingReviewRuns(): string[] {
    const rows = this.sqlite
      .prepare(
        `SELECT h.run_id FROM orchestration_review_handoffs h JOIN orchestration_runs r ON r.id = h.run_id
           WHERE h.state = 'pending' AND h.retry_at <= ? AND r.status = 'completed'`
      )
      .all(Date.now());
    return rows.map((row) => String(row.run_id));
  }

  acceptReview(runId: string): void {
    this.sqlite
      .prepare(
        "UPDATE orchestration_review_handoffs SET state = 'accepted' WHERE run_id = ? AND state = 'pending'"
      )
      .run(runId);
  }

  delayFailedReview(runId: string): boolean {
    const row = this.sqlite
      .prepare(`UPDATE orchestration_review_handoffs SET failures = failures + 1,
      state = CASE WHEN failures >= 2 THEN 'failed' ELSE 'pending' END,
      retry_at = ? + 15000 * (failures + 1) WHERE run_id = ? AND state = 'pending' RETURNING state`)
      .get(Date.now(), runId);
    return row?.state === "failed";
  }

  repairCompletedRuns(includeLegacyCompletions = false): void {
    const candidates = this.sqlite
      .prepare(`SELECT r.id, r.status FROM orchestration_runs r JOIN workspaces w ON w.id = r.mission_workspace_id
      WHERE (r.status IN ('running','integrating') OR (? AND r.status = 'completed' AND w.verify_round = 0))
      AND w.phase = 'build' AND w.status = 'in_progress'
      AND NOT EXISTS (SELECT 1 FROM orchestration_review_handoffs h WHERE h.run_id = r.id)
      AND NOT EXISTS (SELECT 1 FROM orchestration_tasks t JOIN orchestration_attempts a ON a.task_id = t.id
        WHERE t.run_id = r.id AND a.status IN ('starting','running','parked','interrupted'))
      AND r.id = (SELECT id FROM orchestration_runs WHERE mission_workspace_id = w.id ORDER BY created_at DESC, rowid DESC LIMIT 1)
      AND NOT EXISTS (SELECT 1 FROM orchestration_tasks t WHERE t.run_id = r.id AND t.role != 'verify' AND t.status != 'completed')`)
      .all(Number(includeLegacyCompletions));
    for (const candidate of candidates) {
      const runId = String(candidate.id);
      if (
        transaction(this.sqlite, () =>
          this.finalizeMergedRun(runId, candidate.status === "completed")
        )
      ) {
        logFor("dag-scheduler").warn({
          event: "run.finalization_missing",
          runId,
          repaired: true,
        });
      }
    }
  }

  private finalizeMergedRun(
    runId: string,
    repairLegacyCompletion = false
  ): boolean {
    const changed = this.sqlite
      .prepare(`UPDATE orchestration_runs SET status = 'completed', completed_at = COALESCE(completed_at, ?)
      WHERE id = ? AND (status IN ('running','paused','integrating') OR (? AND status = 'completed'))
      AND NOT EXISTS (SELECT 1 FROM orchestration_review_handoffs WHERE run_id = ?)
      AND EXISTS (SELECT 1 FROM orchestration_tasks WHERE run_id = ? AND role != 'verify')
      AND NOT EXISTS (SELECT 1 FROM orchestration_tasks WHERE run_id = ? AND role != 'verify' AND status != 'completed')`)
      .run(
        nowIso(),
        runId,
        Number(repairLegacyCompletion),
        runId,
        runId,
        runId
      );
    if (!changed.changes) {
      return false;
    }
    this.sqlite
      .prepare("INSERT INTO orchestration_review_handoffs(run_id) VALUES (?)")
      .run(runId);
    this.closePendingWakes(runId);
    return true;
  }

  /** Body of `completeTaskAndPromote`; runs inside the caller's transaction. */
  private completeSettledTask(input: CompleteTaskInput): CompleteTaskOutcome {
    const task = this.requireTask(input.taskId);
    const createdAt = nowIso();
    transitionAttempt(this.sqlite, {
      from: [...COMPLETABLE_ATTEMPT_STATUSES],
      id: input.attemptId,
      projection: {
        ended_at: createdAt,
        liveness: "exited",
        updated_at: createdAt,
      },
      to: "completed",
    });
    const artifact: OrchestrationArtifactRow = {
      attemptId: input.attemptId,
      changedFilesJson: JSON.stringify(input.changedFiles ?? []),
      commitSha: input.commitSha ?? null,
      createdAt,
      diffStatText: input.diffStatText ?? null,
      id: randomUUID(),
      outputJson: input.outputJson ?? null,
      summary: input.summary,
      taskId: task.id,
    };
    this.db.insert(orchestrationArtifacts).values(artifact).run();
    const completedTask: OrchestrationTaskRow = {
      ...task,
      resultArtifactId: artifact.id,
      status: "completed",
      updatedAt: createdAt,
    };
    this.db
      .update(orchestrationTasks)
      .set({
        resultArtifactId: artifact.id,
        status: completedTask.status,
        updatedAt: completedTask.updatedAt,
      })
      .where(eq(orchestrationTasks.id, task.id))
      .run();

    const promotedTaskIds: string[] = [];
    const downstream = this.db
      .select()
      .from(orchestrationTaskEdges)
      .where(
        and(
          eq(orchestrationTaskEdges.runId, task.runId),
          eq(orchestrationTaskEdges.fromTaskId, task.id)
        )
      )
      .all();
    for (const edge of downstream) {
      if (this.promoteIfUnblocked(task.runId, edge.toTaskId)) {
        promotedTaskIds.push(edge.toTaskId);
      }
    }
    this.finalizeMergedRun(task.runId);
    return { artifact, promotedTaskIds, task: completedTask };
  }

  /**
   * Replaces one task's **Todos** with the worker's latest checklist. Returns
   * the persisted list so the caller can broadcast exactly what SQLite holds.
   */
  updateTaskTodos(
    taskId: string,
    todos: readonly TaskTodoItemDto[]
  ): readonly TaskTodoItemDto[] {
    return transaction(this.sqlite, (): readonly TaskTodoItemDto[] => {
      const task = this.requireTask(taskId);
      const next: readonly TaskTodoItemDto[] = todos.map((todo) => ({
        content: todo.content,
        status: todo.status,
      }));
      this.db
        .update(orchestrationTasks)
        .set({ todosJson: encodeTodos(next), updatedAt: nowIso() })
        .where(eq(orchestrationTasks.id, task.id))
        .run();
      return next;
    });
  }

  /**
   * Appends one durable worker/leader/watchdog message.
   *
   * `delivery_state` defaults to `delivered`: every caller writes the row when
   * the message already reached its reader (a run note, a worker.s report), and
   * only a wake brief is `pending` until a Leader turn consumes it. The column
   * used to say `pending` for everything, which made "how many undelivered
   * briefs do I have" unanswerable.
   */
  recordMessage(input: RecordMessageInput): OrchestrationMessageRow {
    const message: OrchestrationMessageRow = {
      attemptId: input.attemptId ?? null,
      body: input.body,
      createdAt: nowIso(),
      deliveryState: input.deliveryState ?? "delivered",
      generation: input.generation ?? 1,
      id: randomUUID(),
      kind: input.kind,
      metadataJson: input.metadataJson ?? null,
      runId: input.runId,
      sender: input.sender,
      taskId: input.taskId,
    };
    this.db.insert(orchestrationMessages).values(message).run();
    return message;
  }

  /** Marks messages `delivered` once their consumer actually received them. */
  markMessagesDelivered(messageIds: readonly string[]): number {
    if (messageIds.length === 0) {
      return 0;
    }
    const result = this.db
      .update(orchestrationMessages)
      .set({ deliveryState: "delivered" })
      .where(inArray(orchestrationMessages.id, [...messageIds]))
      .run();
    return Number(result.changes);
  }

  /**
   * Records a Leader brief durably *before* it is handed to the Leader. The row
   * stays `pending` until the hub confirms a turn received it, so a restart can
   * redrive every brief the Leader never saw (review M6) instead of losing it.
   */
  recordPendingWake(input: RecordPendingWakeInput): OrchestrationMessageRow {
    return this.recordMessage({
      attemptId: input.attemptId ?? null,
      body: input.body,
      deliveryState: "pending",
      generation: input.generation,
      kind: "progress",
      metadataJson: WAKE_METADATA_JSON,
      runId: input.runId,
      // A brief is a system escalation, not Leader speech: attributing it to
      // the Leader made its own escalations read as its progress notes.
      sender: "watchdog",
      taskId: input.taskId,
    });
  }

  /**
   * Closes every still-undelivered brief of a finished run. A terminal run has
   * nobody left to wake, so leaving the rows `pending` only makes the ledger
   * claim escalations are owed forever.
   */
  closePendingWakes(runId: string): number {
    const result = this.db
      .update(orchestrationMessages)
      .set({ deliveryState: "delivered" })
      .where(
        and(
          eq(orchestrationMessages.runId, runId),
          eq(orchestrationMessages.deliveryState, "pending"),
          like(orchestrationMessages.metadataJson, WAKE_METADATA_LIKE)
        )
      )
      .run();
    return Number(result.changes);
  }

  /** Flips one wake brief to `delivered`; false when it already was. */
  markWakeDelivered(messageId: string): boolean {
    const result = this.db
      .update(orchestrationMessages)
      .set({ deliveryState: "delivered" })
      .where(
        and(
          eq(orchestrationMessages.id, messageId),
          eq(orchestrationMessages.deliveryState, "pending")
        )
      )
      .run();
    return Number(result.changes) === 1;
  }

  /**
   * Undelivered wake briefs of one run, oldest first and bounded by `limit`, so
   * a wake storm replays as a few briefs instead of one giant turn.
   */
  listPendingWakes(runId: string, limit = 8): OrchestrationMessageRow[] {
    return this.db
      .select()
      .from(orchestrationMessages)
      .where(
        and(
          eq(orchestrationMessages.runId, runId),
          eq(orchestrationMessages.deliveryState, "pending"),
          like(orchestrationMessages.metadataJson, WAKE_METADATA_LIKE)
        )
      )
      .orderBy(orchestrationMessages.createdAt)
      .limit(limit)
      .all();
  }

  /**
   * The receipt stored for `(scopeId, requestId)`, or `null` before the first
   * write. The two-step `peekReceipt` / `recordReceipt` pair is how callers
   * whose mutation is an `Effect` — and therefore cannot run inside the
   * synchronous transaction `withIdempotentReceipt` needs — replay a call.
   */
  peekReceipt(input: ReceiptKeyInput): ReceiptSnapshot | null {
    const row = this.db
      .select({ resultJson: orchestrationMutationReceipts.resultJson })
      .from(orchestrationMutationReceipts)
      .where(
        and(
          eq(orchestrationMutationReceipts.scopeId, input.scopeId),
          eq(orchestrationMutationReceipts.requestId, input.requestId)
        )
      )
      .get();
    return row === undefined ? null : { resultJson: row.resultJson };
  }

  /**
   * Stores one receipt. Two writers for the same `(scopeId, requestId)` cannot
   * both land — the pair is the primary key — and the first result wins, so a
   * racing replay is a no-op instead of a constraint error.
   */
  recordReceipt(input: RecordReceiptInput): void {
    this.db
      .insert(orchestrationMutationReceipts)
      .values({
        commandType: input.commandType,
        createdAt: nowIso(),
        requestId: input.requestId,
        resultJson: input.resultJson,
        scopeId: input.scopeId,
      })
      .onConflictDoNothing()
      .run();
  }

  /**
   * Drops the receipts of one scope (one workspace). Receipts exist to absorb a
   * harness replay of a single tool call, and a replay never crosses turns, so
   * the ledger is pruned at every turn end instead of growing forever. Scoped
   * deletion is the cheaper prune here: the receipt table has no turn column,
   * and a scope only ever accumulates the handful of guarded calls its turns
   * made.
   */
  pruneReceiptsForScope(scopeId: string): number {
    const result = this.db
      .delete(orchestrationMutationReceipts)
      .where(eq(orchestrationMutationReceipts.scopeId, scopeId))
      .run();
    return Number(result.changes);
  }

  /**
   * Runs `fn` at most once per `(scopeId, requestId)`: a replay returns the
   * stored JSON result instead of re-running the mutation. `fn` must return a
   * JSON-serializable value and must be synchronous, because it executes inside
   * the same SQLite transaction as the ledger write.
   */
  withIdempotentReceipt<T>(input: IdempotentReceiptInput, fn: () => T): T {
    return transaction(this.sqlite, (): T => {
      const existing = this.db
        .select()
        .from(orchestrationMutationReceipts)
        .where(
          and(
            eq(orchestrationMutationReceipts.scopeId, input.scopeId),
            eq(orchestrationMutationReceipts.requestId, input.requestId)
          )
        )
        .get();
      if (existing !== undefined) {
        return JSON.parse(existing.resultJson) as T;
      }
      const result = fn();
      this.db
        .insert(orchestrationMutationReceipts)
        .values({
          commandType: input.commandType,
          createdAt: nowIso(),
          requestId: input.requestId,
          resultJson: JSON.stringify(result),
          scopeId: input.scopeId,
        })
        .run();
      return result;
    });
  }

  /** Flips `taskId` to `ready` when every incoming edge's source is `completed`. */
  private promoteIfUnblocked(runId: string, taskId: string): boolean {
    const task = this.db
      .select()
      .from(orchestrationTasks)
      .where(eq(orchestrationTasks.id, taskId))
      .get();
    if (task === undefined || task.status !== "pending") {
      return false;
    }
    const incoming = this.db
      .select()
      .from(orchestrationTaskEdges)
      .where(
        and(
          eq(orchestrationTaskEdges.runId, runId),
          eq(orchestrationTaskEdges.toTaskId, taskId)
        )
      )
      .all();
    const allUpstreamCompleted = incoming.every((edge) => {
      const upstream = this.db
        .select({ status: orchestrationTasks.status })
        .from(orchestrationTasks)
        .where(eq(orchestrationTasks.id, edge.fromTaskId))
        .get();
      return upstream?.status === "completed";
    });
    if (!allUpstreamCompleted) {
      return false;
    }
    this.db
      .update(orchestrationTasks)
      .set({ status: "ready", updatedAt: nowIso() })
      .where(eq(orchestrationTasks.id, taskId))
      .run();
    return true;
  }

  /** Body of `recordAttemptFailure`; runs inside the caller's transaction. */
  private settleAttemptFailure(
    input: RecordAttemptFailureInput
  ): AttemptFailureOutcome {
    const attempt = this.requireAttempt(input.attemptId);
    if (!SETTLEABLE_ATTEMPT_STATUSES.includes(attempt.status)) {
      return {
        alreadySettled: true,
        attempt,
        circuitBroken: attempt.status === "circuit_broken",
        task: this.requireTask(attempt.taskId),
      };
    }
    const task = this.requireTask(attempt.taskId);
    const endedAt = nowIso();
    const failureCount = task.failureCount + 1;
    const exhausted = failureCount >= task.maxRetries;
    transitionAttempt(this.sqlite, {
      from: [...SETTLEABLE_ATTEMPT_STATUSES],
      id: attempt.id,
      projection: {
        ended_at: endedAt,
        failed_stage: input.failedStage,
        last_error: input.lastError ?? null,
        liveness: "exited",
        updated_at: endedAt,
      },
      to: exhausted ? "circuit_broken" : "failed",
    });
    const settledAttempt = this.requireAttempt(attempt.id);
    // The task reopens only when the attempt that just died was its last live
    // one; a sibling's failure must leave a task its other worker still holds.
    const stillLive = this.countLiveAttemptsForTask(task.id);
    if (stillLive > 0 || !REOPENABLE_TASK_STATUSES.includes(task.status)) {
      return { attempt: settledAttempt, circuitBroken: false, task };
    }
    const settled = transitionTask(this.sqlite, {
      from: [...REOPENABLE_TASK_STATUSES],
      id: task.id,
      projection: {
        failure_count: failureCount,
        updated_at: endedAt,
      },
      to: exhausted ? "failed" : "ready",
    });
    if (!settled.changed) {
      return { attempt: settledAttempt, circuitBroken: false, task };
    }
    return {
      attempt: settledAttempt,
      circuitBroken: exhausted,
      task: this.requireTask(task.id),
    };
  }

  /** Live workers (`starting`/`running`/`parked`) a task currently holds. */
  private countLiveAttemptsForTask(taskId: string): number {
    const row = this.db
      .select({ count: sql<number>`count(*)` })
      .from(orchestrationAttempts)
      .where(
        and(
          eq(orchestrationAttempts.taskId, taskId),
          inArray(orchestrationAttempts.status, [...LIVE_ATTEMPT_STATUSES])
        )
      )
      .get();
    return Number(row?.count ?? 0);
  }

  private requireAttempt(attemptId: string): OrchestrationAttemptRow {
    const attempt = this.db
      .select()
      .from(orchestrationAttempts)
      .where(eq(orchestrationAttempts.id, attemptId))
      .get();
    if (attempt === undefined) {
      throw new Error(`orchestration attempt not found: ${attemptId}`);
    }
    return attempt;
  }

  private requireTask(taskId: string): OrchestrationTaskRow {
    const task = this.db
      .select()
      .from(orchestrationTasks)
      .where(eq(orchestrationTasks.id, taskId))
      .get();
    if (task === undefined) {
      throw new Error(`orchestration task not found: ${taskId}`);
    }
    return task;
  }
}
