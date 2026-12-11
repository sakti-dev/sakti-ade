import { randomUUID } from "node:crypto";
import fs from "node:fs";

import { and, asc, desc, eq, inArray, ne, sql } from "drizzle-orm";
import type { Scope, Semaphore } from "effect";
import { Cause, Duration, Effect } from "effect";

import { seedCodedbIndex } from "../codedb/codedb-index.ts";
import type { Db } from "../db/db.ts";
import {
  orchestrationArtifacts,
  orchestrationAttempts,
  orchestrationRuns,
  orchestrationTaskEdges,
  orchestrationTasks,
  workspaces,
} from "../db/schema.ts";
import type { CompletionGate } from "../hub/startup-gate.ts";
import { logFor } from "../logging/logger.ts";
import { missionError } from "../mission/mission-service.ts";
import type { MissionError } from "../mission/mission-service.ts";
import type { SequentialOrchestrationInput } from "../mission/orchestration-snapshot.ts";
import {
  listMissionSpecFiles,
  missionSlugFromId,
  missionSpecDirRelative,
} from "../mission/spec-files.ts";
import type {
  MissionOrchestrationSnapshotDto,
  OrchestratorEdgeDto,
  OrchestratorEdgeState,
  OrchestratorNodeDto,
  OrchestratorNodeHealth,
  OrchestratorNodeRole,
  OrchestratorNodeStatus,
  TaskTodoItemDto,
} from "../protocol.ts";
import { make as makeKeyedLock } from "../shared/keyed-lock.ts";
import { runGit } from "../worktree/git.ts";
import type { WorktreeSetupResult } from "../worktree/worktree-setup.ts";
import { detectSetupCommand } from "../worktree/worktree-setup.ts";
import type { ReapedAttempt } from "./attempt-reaper.ts";
import {
  RUNNING_ATTEMPT_DEADLINE_MS,
  STARTING_ATTEMPT_DEADLINE_MS,
} from "./attempt-reaper.ts";
import {
  commitMissionSpecFiles,
  createWorkerWorktree,
  integrateWorkerAttempt,
  planWorkerWorktree,
  removeWorkerWorktree,
} from "./branch-integrator.ts";
import type {
  NormalizedTaskSpec,
  OwnedPathOverlap,
  TaskEdgeInput,
  TaskRole,
  TaskSpecInput,
} from "./dag-graph.ts";
import { detectOverlappingOwnedPaths, validateDagGraph } from "./dag-graph.ts";
import {
  LifecycleConflictError,
  newRuntimeEpoch,
} from "./lifecycle-transition.ts";
import { missionWorktreeLock } from "./mission-worktree-lock.ts";
import {
  contractFilesOf,
  SCHEDULABLE_RUN_STATUSES,
  seedTodosJson,
  todosOfTask,
} from "./orchestration-store.ts";
import type {
  AttemptFailureOutcome,
  CompleteTaskInput,
  CompleteTaskOutcome,
  CreatedRunGraph,
  OrchestrationArtifactRow,
  OrchestrationAttemptRow,
  OrchestrationFailedStage,
  OrchestrationMessageRow,
  OrchestrationRunRow,
  OrchestrationRunSnapshot,
  OrchestrationRunStatus,
  OrchestrationStore,
  OrchestrationTaskRow,
  OrchestrationTaskStatus,
  RecordAttemptFailureInput,
} from "./orchestration-store.ts";
import type { WatchdogAlert, WatchdogToolEvent } from "./struggle-watchdog.ts";
import { StruggleWatchdog } from "./struggle-watchdog.ts";
import { parseIsoMs } from "./timestamps.ts";

/**
 * Phase 2 `DagScheduler`: owns the DB-backed task DAG of one Mission `dag` /
 * `max` build, spawns one worker workspace + git worktree per ready task,
 * serializes `BranchIntegrator` merges behind a per-Mission semaphore, and
 * projects live run state into the Orchestrator DAG the desktop renders.
 *
 * Blocking work (git, SQLite) stays synchronous and result-typed; only the
 * harness callbacks are `Effect`s, so the same scheduler serves the `/mcp`
 * transport, the `ChatHub` turn lifecycle, and the tests.
 */

/** Ready tasks a `dag` run executes at once (the schema default is the same). */
export const DEFAULT_MAX_CONCURRENT = 4;

/** Task role whose completion does not gate the review handoff. */
const VERIFY_ROLE: TaskRole = "verify";

/** Final integration/typecheck task `max` mode appends after every slice. */
const WIRE_ROLE: TaskRole = "wire";

/** Stable key of the wire task `max` mode appends to the graph. */
export const WIRE_TASK_KEY = "wire-integrate";

/** A task without an explicit `role` is a worker slice. */
const DEFAULT_TASK_ROLE: TaskRole = "worker";

/** A `steer` newer than this keeps the steered task's incoming edges amber. */
const STEER_EDGE_RECENT_MS = 60_000;

/** A `watchdog_alert` older than this no longer marks a worker `struggling`. */
const WATCHDOG_ALERT_RECENT_MS = 120_000;

/**
 * Minimum gap between heartbeat writes for one attempt. Streaming output fires
 * per chunk, and the reaper's deadlines are minutes long, so this only has to
 * be far smaller than them.
 */
const ATTEMPT_HEARTBEAT_INTERVAL_MS = 10_000;

/** Bounded `outputJson` preview embedded in downstream worker prompts. */
const OUTPUT_PREVIEW_LIMIT = 400;

/** Checklist marker rendered for each **Todo** status in a worker prompt. */
const TODO_MARK: Readonly<Record<TaskTodoItemDto["status"], string>> = {
  completed: "x",
  in_progress: "~",
  pending: " ",
};

/** Attempt statuses that still hold a concurrency slot. */
const SLOT_HOLDING_ATTEMPT_STATUSES: readonly OrchestrationAttemptRow["status"][] =
  ["starting", "running"];

/** Run statuses the scheduler may still drive work for; the store owns the list. */
export { SCHEDULABLE_RUN_STATUSES } from "./orchestration-store.ts";

const MAX_REVIVAL_CHAIN = 3;
const INTERRUPTED_RUN_REFUSAL =
  "run interrupted by an app restart — the human must press Resume All; it will continue this task in place";

/** Attempt statuses a `manage_task` cancel may still stop. */
const CANCELLABLE_ATTEMPT_STATUSES = new Set<OrchestrationAttemptRow["status"]>(
  ["starting", "running", "parked"]
);

/**
 * Task statuses `manage_task retry` may reset. `failed` only: a `completed`
 * slice's branch is already merged (a retry would merge superseded work twice),
 * a `cancelled` one would come back with its cancelled subtree still cancelled,
 * and a live/parked task still has a harness attached.
 */
const RETRYABLE_TASK_STATUSES = new Set<OrchestrationTaskStatus>(["failed"]);

const latestWorkerQuestion = (
  store: OrchestrationStore,
  runId: string,
  attemptId: string
): OrchestrationMessageRow | undefined => {
  let question: OrchestrationMessageRow | undefined;
  for (const message of store.getRunSnapshot(runId)?.messages ?? []) {
    if (
      message.attemptId === attemptId &&
      message.kind === "question" &&
      message.sender === "worker"
    ) {
      question = message;
    }
  }
  return question;
};

/**
 * Task statuses that end a run's work: nothing can ever launch for them again.
 * `integrating` is deliberately absent — a task mid-merge is still working.
 */
const TERMINAL_TASK_STATUSES = new Set<OrchestrationTaskStatus>([
  "completed",
  "failed",
  "cancelled",
]);

/**
 * The Leader brief a reap produces when the resecheduled task could not start:
 * the task is `ready` with no worker, which is the silent stall the reap exists
 * to prevent, so the Leader has to be told what died and what remains.
 */
const buildReapedAttemptPrompt = (input: {
  readonly attemptNumber: number;
  readonly idleSeconds: number;
  readonly taskKey: string;
  readonly taskTitle: string;
}): string =>
  [
    `# Escalation: task \`${input.taskKey}\` (${input.taskTitle}) lost its worker`,
    "",
    `Attempt #${input.attemptNumber} went ${input.idleSeconds}s without any worker activity and was reaped: the harness was stopped and its workspace released.`,
    "The task is `ready` again but no worker could start for it, so the run will not progress on its own.",
    "",
    "Next: read `orchestration_status` to see why it is not launching, then `manage_task retry` the failed upstream task, or `manage_task cancel` this one and split it if its slice is too large.",
  ].join("\n");

/**
 * The `manage_task retry` refusal for a task whose worker is still attached.
 * A parked worker is the interesting case: it is alive and waiting for an
 * answer, so a retry would start a second harness on the same slice. The
 * message has to name the action that actually helps.
 */
const retryRefusalMessage = (
  task: OrchestrationTaskRow,
  live: OrchestrationAttemptRow
): string => {
  const attempt = `attempt #${live.attemptNumber}, ${live.status}`;
  if (live.status === "parked") {
    return `task "${task.key}" has a live worker (${attempt}); it is parked and waiting on your reply — answer it with \`message_worker\`, or \`manage_task cancel\` first if you really want a restart`;
  }
  return `task "${task.key}" has a live worker (${attempt}); retry only resets \`failed\` tasks — cancel it first if you really want a restart`;
};

/** What a `manage_task retry` reset did, with the reason when it refused. */
type RetryOutcome =
  | { readonly ok: true }
  | {
      readonly reason: "live_worker";
      readonly live: OrchestrationAttemptRow;
    }
  | { readonly reason: "not_retryable" };

const nowIso = (): string => new Date().toISOString();

/** Scheduler input for one Mission build DAG. */
export interface StartDagRunInput {
  readonly missionId: string;
  readonly mode: "dag" | "max";
  readonly tasks: readonly TaskSpecInput[];
  readonly edges?: readonly TaskEdgeInput[] | undefined;
  readonly maxConcurrent?: number | undefined;
  /** Contract Freeze prose the Leader froze before this run (optional). */
  readonly contractSummary?: string | undefined;
  /** Repo-relative contract files frozen on the Mission branch (optional). */
  readonly contractFiles?: readonly string[] | undefined;
}

/** Git/repo facts the scheduler needs for one Mission. */
export interface DagMissionContext {
  readonly missionId: string;
  readonly projectId: string;
  readonly projectRoot: string;
  readonly missionBranch: string;
  readonly missionWorktreePath: string;
  /**
   * Spec/ticket paths of `.agents/missions/<slug>/` handed to every worker
   * prompt. Omitted contexts are filled from disk on demand.
   */
  readonly specFiles?: readonly string[] | undefined;
}

/**
 * The durable brief row a wake prompt came from, so the consumer that actually
 * delivers the turn can mark the row delivered.
 */
export interface LeaderWakeRef {
  readonly wakeId: string;
}

/** The `ChatHub` capabilities the scheduler drives (no env requirements). */
export interface DagSchedulerCallbacks {
  /** Re-projects and broadcasts `mission.orchestration.updated`. */
  readonly broadcastOrchestration: (
    missionWorkspaceId: string
  ) => Effect.Effect<void>;
  /** Stops the harness turn of a worker workspace (task cancel / split). */
  readonly cancelWorkerTurn: (workerWorkspaceId: string) => Effect.Effect<void>;
  /** Resolves the Mission's repo/worktree facts. */
  readonly missionContext: (
    missionWorkspaceId: string
  ) => Effect.Effect<DagMissionContext | null>;
  /** Drops the worker's harness session once its attempt is finished. */
  readonly releaseWorkerWorkspace: (
    workerWorkspaceId: string
  ) => Effect.Effect<void>;
  /** Marks the Mission ready for Adversarial Review once the DAG is done. */
  readonly requestVerify: (
    missionWorkspaceId: string,
    runId: string
  ) => Effect.Effect<"accepted" | "obsolete" | "deferred", MissionError>;
  /** Runs the project's setup command (e.g. `bun install`) in a fresh Worker worktree. */
  readonly setupWorktree: (
    worktreePath: string
  ) => Effect.Effect<WorktreeSetupResult>;
  /**
   * Starts (or restarts) one worker ACP turn in its worktree. "queued" means
   * the prompt waits behind an active turn and is delivered at its end, so the
   * attempt must not read as dispatched yet.
   */
  readonly startWorkerTurn: (
    workerWorkspaceId: string,
    prompt: string,
    missionWorkspaceId: string
  ) => Effect.Effect<"queued" | "sent">;
  /** Delivers a Leader `steer` into the running worker turn. */
  readonly steerWorkerTurn: (
    workerWorkspaceId: string,
    message: string
  ) => Effect.Effect<void>;
  /**
   * Wakes the Mission (Leader) session with a question or failure packet. The
   * `wake` ref names the durable brief row the prompt came from, so the hub can
   * mark it delivered once a turn really received it.
   */
  readonly wakeLeader: (
    missionWorkspaceId: string,
    prompt: string,
    wake?: LeaderWakeRef
  ) => Effect.Effect<void>;
}

/** Why a launch claim was refused; the pass reacts per reason. */
type ClaimRefusal =
  | "capacity"
  | "run_not_schedulable"
  | "task_has_live_attempt"
  | "task_not_ready";

/** The claim's answer: the settled launch, or the reason it did not happen. */
type ClaimOutcome =
  | { readonly claimed: ClaimedLaunch }
  | { readonly refused: ClaimRefusal | "unknown_mission" };

/** What one committed launch claim settled before any slow work begins. */
interface ClaimedLaunch {
  readonly attempt: OrchestrationAttemptRow;
  readonly branch: string;
  readonly context: DagMissionContext;
  readonly run: OrchestrationRunRow;
  readonly task: OrchestrationTaskRow;
  readonly workerWorkspaceId: string;
  readonly worktreePath: string;
}

export interface DagSchedulerOptions {
  readonly store: OrchestrationStore;
  readonly db: Db;
  readonly callbacks: DagSchedulerCallbacks;
  /** Injectable health tracker so tests can pin the clock and thresholds. */
  readonly watchdog?: StruggleWatchdog | undefined;
  /**
   * Scope a claimed attempt's slow preparation (git worktree, codedb seed,
   * setup install, first turn) forks onto, so one worker's install never
   * blocks the scheduler. The hub passes its own scope; without one the
   * preparation runs inline and the scheduling pass blocks on it.
   */
  readonly prepareScope?: Scope.Scope | undefined;
  /**
   * Opens once boot recovery finishes. Launches wait on it, so a resume or a
   * schedule that arrives mid-recovery cannot race the settlements it writes.
   */
  readonly recoveryGate?: CompletionGate | undefined;
}

/** What one scheduler command did, surfaced verbatim by the `/mcp` tools. */
export interface DagSchedulerResult {
  readonly taskId: string;
  readonly taskStatus: OrchestrationTaskStatus;
  readonly detail: string;
}

/** Worker → leader pointer to one upstream task result. */
export interface UpstreamArtifactPointer {
  readonly key: string;
  readonly summary: string;
  readonly changedFiles: readonly string[];
  readonly outputJson: string | null;
}

const TASK_NODE_STATUS: Record<
  OrchestrationTaskStatus,
  OrchestratorNodeStatus
> = {
  cancelled: "failed",
  completed: "done",
  failed: "failed",
  integrating: "active",
  parked: "parked",
  pending: "waiting",
  ready: "waiting",
  running: "active",
};

const TASK_NODE_ROLE: Record<TaskRole, OrchestratorNodeRole> = {
  contract: "wire",
  verify: "verify",
  wire: "wire",
  worker: "worker",
};

const EDGE_STATE_FOR_TARGET: Record<
  OrchestratorNodeStatus,
  OrchestratorEdgeState
> = {
  active: "active",
  done: "done",
  failed: "active-amber",
  interrupted: "active-amber",
  parked: "active-amber",
  waiting: "waiting",
};

const PHASE_TO_GRAPH_PHASE: Record<
  SequentialOrchestrationInput["phase"],
  MissionOrchestrationSnapshotDto["phase"]
> = {
  build: "workers",
  done: "done",
  // Onboarding never runs the specify → build → verify pipeline.
  onboarding: "specify",
  verify: "verify",
  specify: "specify",
};

const attemptSubtitle = (input: {
  readonly attemptNumber: number | undefined;
  readonly status: OrchestrationTaskStatus | "interrupted";
}): string => {
  const attempt =
    input.attemptNumber === undefined
      ? "queued"
      : `attempt ${input.attemptNumber}`;
  switch (input.status) {
    case "parked": {
      return `${attempt} · awaiting leader`;
    }
    case "failed":
    case "cancelled": {
      return `${attempt} · needs attention`;
    }
    case "integrating": {
      return `${attempt} · merging`;
    }
    case "interrupted": {
      return `${attempt} · interrupted`;
    }
    default: {
      return attempt;
    }
  }
};

/**
 * Newest attempt first. `rowid` is SQLite's insertion order, which is the only
 * honest "latest" for a task whose `attempt_number` an older migration
 * renumbered: the ids are random UUIDs, so ordering by `id` would be arbitrary.
 */
const NEWEST_ATTEMPT_FIRST = desc(sql`rowid`);

const parseStringArray = (json: string): readonly string[] => {
  try {
    const parsed: unknown = JSON.parse(json);
    if (!Array.isArray(parsed)) {
      return [];
    }
    return parsed.filter((entry): entry is string => typeof entry === "string");
  } catch {
    return [];
  }
};

/**
 * Spec/ticket paths a worker prompt lists: the Mission context's own list when
 * the caller resolved it, otherwise read from `.agents/missions/<slug>/` in the
 * Mission worktree so every worker still gets the approved spec on disk.
 */
const specFilePaths = (
  context: DagMissionContext,
  missionWorkspaceId: string
): readonly string[] => {
  if (context.specFiles !== undefined) {
    return context.specFiles;
  }
  const slug = missionSlugFromId(missionWorkspaceId);
  if (slug.length === 0) {
    return [];
  }
  return listMissionSpecFiles(context.missionWorktreePath, slug).map(
    (file) => `${missionSpecDirRelative(slug)}/${file.path}`
  );
};

/**
 * Projects one DB-backed run into the shared Orchestrator DAG snapshot: task
 * nodes keep their `attemptNumber`, `workerWorkspaceId`, and health, and every
 * stored dependency becomes an edge whose state mirrors its target node.
 */
export const buildDbOrchestrationSnapshot = (
  snapshot: OrchestrationRunSnapshot,
  mission: SequentialOrchestrationInput
): MissionOrchestrationSnapshotDto => {
  const latestAttempt = new Map<string, OrchestrationAttemptRow>();
  for (const attempt of snapshot.attempts) {
    const current = latestAttempt.get(attempt.taskId);
    if (
      current === undefined ||
      current.attemptNumber <= attempt.attemptNumber
    ) {
      latestAttempt.set(attempt.taskId, attempt);
    }
  }

  const nowMs = Date.now();
  const alerts = new Map<string, string>();
  const alertAt = new Map<string, number>();
  const steeredAt = new Map<string, number>();
  for (const message of snapshot.messages) {
    const createdAt = parseIsoMs(message.createdAt);
    if (message.kind === "watchdog_alert") {
      if (nowMs - createdAt > WATCHDOG_ALERT_RECENT_MS) {
        continue;
      }
      alerts.set(message.taskId, message.body);
      alertAt.set(message.taskId, createdAt);
      continue;
    }
    if (message.kind === "steer") {
      steeredAt.set(
        message.taskId,
        Math.max(steeredAt.get(message.taskId) ?? 0, createdAt)
      );
    }
  }

  // A steer newer than the alert means the Leader already intervened, so the
  // node stops showing `struggling` and its incoming edges turn `steering`.
  const steeredTaskIds = new Set<string>();
  for (const [taskId, createdAt] of steeredAt) {
    const alerted = alertAt.get(taskId);
    if (alerted !== undefined && createdAt > alerted) {
      alerts.delete(taskId);
      alertAt.delete(taskId);
    }
    if (nowMs - createdAt <= STEER_EDGE_RECENT_MS) {
      steeredTaskIds.add(taskId);
    }
  }

  const nodes: OrchestratorNodeDto[] = snapshot.tasks.map((task) => {
    const attempt = latestAttempt.get(task.id);
    const alert = alerts.get(task.id);
    const todos = todosOfTask(task);
    const nodeStatus: OrchestratorNodeStatus =
      attempt?.status === "interrupted"
        ? "interrupted"
        : TASK_NODE_STATUS[task.status];
    const health: OrchestratorNodeHealth =
      task.status === "parked"
        ? "asking"
        : alert === undefined
          ? "healthy"
          : "struggling";
    return {
      ...(attempt === undefined
        ? {}
        : { attemptNumber: attempt.attemptNumber }),
      branch: attempt?.branch ?? mission.branch,
      detail:
        task.description.trim().length === 0 ? null : task.description.trim(),
      health,
      id: task.id,
      ...(alert === undefined ? {} : { lastAlert: alert }),
      missionStep: task.role === VERIFY_ROLE ? "verify" : "build",
      role: TASK_NODE_ROLE[task.role],
      status: nodeStatus,
      subtitle: attemptSubtitle({
        attemptNumber: attempt?.attemptNumber,
        status: nodeStatus === "interrupted" ? "interrupted" : task.status,
      }),
      title: task.title,
      ...(todos.length === 0 ? {} : { todos }),
      ...(attempt === undefined
        ? {}
        : { workerWorkspaceId: attempt.workerWorkspaceId }),
    };
  });

  const statusById = new Map(
    snapshot.tasks.map(
      (task) =>
        [
          task.id,
          latestAttempt.get(task.id)?.status === "interrupted"
            ? "interrupted"
            : TASK_NODE_STATUS[task.status],
        ] as const
    )
  );
  const edges: OrchestratorEdgeDto[] = [];
  for (const edge of snapshot.edges) {
    const target = statusById.get(edge.toTaskId);
    if (target === undefined) {
      continue;
    }
    edges.push({
      from: edge.fromTaskId,
      state:
        target === "active" && steeredTaskIds.has(edge.toTaskId)
          ? "steering"
          : EDGE_STATE_FOR_TARGET[target],
      to: edge.toTaskId,
    });
  }

  return {
    edges,
    awaitingResume: snapshot.run.status === "interrupted",
    mode: snapshot.run.mode,
    nodes,
    phase:
      PHASE_TO_GRAPH_PHASE[mission.status === "done" ? "done" : mission.phase],
    workspaceId: mission.id,
  };
};

const previewJson = (outputJson: string | null): string | null => {
  if (outputJson === null) {
    return null;
  }
  const compact = outputJson.trim();
  if (compact.length === 0) {
    return null;
  }
  return compact.length <= OUTPUT_PREVIEW_LIMIT
    ? compact
    : `${compact.slice(0, OUTPUT_PREVIEW_LIMIT)}…`;
};

const renderUpstream = (
  upstream: readonly UpstreamArtifactPointer[]
): string => {
  if (upstream.length === 0) {
    return "- None — this is a root task.";
  }
  return upstream
    .map((entry) => {
      const files =
        entry.changedFiles.length === 0
          ? "no file list recorded"
          : entry.changedFiles.slice(0, 12).join(", ");
      const output = previewJson(entry.outputJson);
      const outputLine = output === null ? "" : `\n  output: \`${output}\``;
      return `- \`${entry.key}\`: ${entry.summary.trim()}\n  files: ${files}${outputLine}`;
    })
    .join("\n");
};

/** `## Mission spec files` section; empty when the Mission has no spec files. */
const renderSpecFiles = (specFiles: readonly string[]): string => {
  if (specFiles.length === 0) {
    return "";
  }
  const list = specFiles.map((file) => `- \`${file}\``).join("\n");
  return `
## Mission spec files
Read these first — they are the Mission's approved spec and work slices:
${list}
`;
};

/**
 * `## Frozen contract` section; empty when the run froze no shared interfaces.
 * A worker that redefines one of these files cannot typecheck against the rest
 * of the build, so the section doubles as the reason to ask instead of edit.
 */
const renderFrozenContract = (input: {
  readonly contractFiles: readonly string[];
  readonly contractSummary: string;
  readonly missionBranch: string;
}): string => {
  const { contractFiles, contractSummary } = input;
  if (contractSummary.length === 0 && contractFiles.length === 0) {
    return "";
  }
  const parts: string[] = [];
  if (contractSummary.length > 0) {
    parts.push(contractSummary);
  }
  if (contractFiles.length > 0) {
    parts.push(
      `Frozen files:\n${contractFiles.map((file) => `- \`${file}\``).join("\n")}`
    );
  }
  return `
## Frozen contract
The Leader wrote and committed these shared interfaces on \`${input.missionBranch}\` before your worktree was cut, so they exist on disk in your worktree right now.

${parts.join("\n\n")}

Read them before you write code and build against them exactly. Do not redefine shared interfaces these files already declare (DB schemas, protocol DTOs, service signatures, client stubs); if one does not fit your slice, call \`message_leader\` instead of changing it unilaterally.
`;
};

/**
 * `## Todos` section; empty when the slice was authored without a checklist.
 * The single `in_progress` step tells the worker where to resume after a
 * restart or a retry.
 */
const renderTodos = (todos: readonly TaskTodoItemDto[]): string => {
  if (todos.length === 0) {
    return "";
  }
  const list = todos
    .map(
      (todo, index) =>
        `${index + 1}. [${TODO_MARK[todo.status]}] ${todo.content}`
    )
    .join("\n");
  return `
## Todos
Work through this checklist in order and keep it current with \`update_todos({ todos })\` — mark exactly one step \`in_progress\` while you work and \`completed\` as it lands.
${list}
`;
};

/** The prompt one worker receives when its attempt starts. */
export const buildWorkerPrompt = (input: {
  readonly attemptNumber: number;
  readonly missionBranch: string;
  readonly missionId: string;
  readonly outputSchemaJson: string | null;
  readonly ownedPaths: readonly string[];
  readonly taskDescription: string;
  readonly taskKey: string;
  readonly taskTitle: string;
  readonly upstream: readonly UpstreamArtifactPointer[];
  readonly worktreePath: string;
  readonly contractFiles?: readonly string[] | undefined;
  readonly contractSummary?: string | null | undefined;
  readonly specFiles?: readonly string[] | undefined;
  readonly todos?: readonly TaskTodoItemDto[] | undefined;
}): string => {
  const ownedPaths =
    input.ownedPaths.length === 0
      ? "- (unscoped: keep every change minimal and local to this task)"
      : input.ownedPaths.map((owned) => `- \`${owned}\``).join("\n");
  const schemaSection =
    input.outputSchemaJson === null
      ? ""
      : `\n\`complete_task\` output must satisfy this JSON Schema:\n\`\`\`json\n${input.outputSchemaJson}\n\`\`\`\n`;
  const specFilesSection = renderSpecFiles(input.specFiles ?? []);
  const contractSection = renderFrozenContract({
    contractFiles: input.contractFiles ?? [],
    contractSummary: (input.contractSummary ?? "").trim(),
    missionBranch: input.missionBranch,
  });
  const todosSection = renderTodos(input.todos ?? []);

  return `# Orchestration task \`${input.taskKey}\` — ${input.taskTitle}

You are one worker in a parallel Mission build. Implement exactly this task in your own git worktree, commit your work, then report with \`complete_task\`.

## Mission
- Mission: \`${input.missionId}\` on branch \`${input.missionBranch}\`
- Your worktree: \`${input.worktreePath}\` (attempt ${input.attemptNumber})
- Other workers run in parallel in their own worktrees. Never touch files outside your owned paths and never run \`git merge\`, \`git rebase\`, or \`git checkout\` of another branch.
- Explore code with the \`codedb\` MCP tools first when the server attaches them (\`context\`, \`explain\`/\`around\`, \`callpath\`, \`list_dir\`, \`status\`) instead of shell \`rg\`/\`grep\`/\`cat\` on indexed source files; the server rejects those and redirects you here.
${specFilesSection}${contractSection}
## Task
${input.taskDescription.trim()}

## Owned paths
${ownedPaths}

## Upstream results you build on
${renderUpstream(input.upstream)}
${todosSection}
## Before you report
- Run the typecheck and the tests that cover your slice, and make sure they pass.
- Commit your work in your worktree.
- Then call \`complete_task\`.

## Report back with the Mission MCP tools
- \`message_leader({ kind: "progress", message })\` — post a short progress note without stopping.
- \`message_leader({ kind: "question", message })\` — ask the leader and stop; your concurrency slot is released until it replies.
- \`message_leader({ kind: "stuck", message })\` — escalate a blocker you cannot resolve within scope.
- \`update_todos({ todos })\` — replace your **Todos** list with \`{ content, status }\` items, where \`status\` is \`"pending"\`, \`"in_progress"\`, or \`"completed"\`. Call it as each step starts and lands so the Orchestrator shows live progress; you may refine the steps if the work splits differently. Unfinished **Todos** never block \`complete_task\`.
- \`complete_task({ summary, outputJson })\` — finish only after your checks pass; the leader merges your branch and unblocks downstream tasks.${schemaSection}`;
};

/** The prompt that continues an existing attempt after a human resume. */
export const buildContinuationPrompt = (input: {
  readonly attemptNumber: number;
  readonly missionBranch: string;
  readonly ownedPaths: readonly string[];
  readonly taskDescription: string;
  readonly taskKey: string;
  readonly taskTitle: string;
  readonly worktreePath: string;
}): string => {
  const ownedPaths =
    input.ownedPaths.length === 0
      ? "- (unscoped: keep every change minimal and local to this task)"
      : input.ownedPaths.map((owned) => `- \`${owned}\``).join("\n");
  return `# Continue task \`${input.taskKey}\` — ${input.taskTitle}

The app restarted while attempt ${input.attemptNumber} was working in \`${input.worktreePath}\` on branch \`${input.missionBranch}\`. Continue the same task in this same worktree and harness session; do not create a new branch or restart completed work.

Commands started before the interruption may have completed or may still be running. Inspect the worktree, git status, running processes, and test state before repeating any state-changing operation.

## Task
${input.taskDescription.trim()}

## Owned paths
${ownedPaths}

Finish the remaining work, run the relevant checks, commit it, and call \`complete_task\`. Use \`message_leader\` for progress or questions.`;
};

/** The prompt that continues an attempt whose branch conflicted on merge. */
export const buildConflictRepairPrompt = (input: {
  readonly conflictPaths: readonly string[];
  readonly missionBranch: string;
  readonly taskKey: string;
  readonly taskTitle: string;
  readonly worktreePath: string;
}): string => `# Conflict repair for task \`${input.taskKey}\` — ${input.taskTitle}

Merging your branch into \`${input.missionBranch}\` conflicted in:
${input.conflictPaths.length === 0 ? "- (no file list recorded)" : input.conflictPaths.map((file) => `- \`${file}\``).join("\n")}

Inside \`${input.worktreePath}\`:
1. Run \`git merge ${input.missionBranch}\` and resolve every conflict, keeping the behaviour your task owns.
2. Commit the resolution.
3. Run the checks your task needs.
4. Call \`complete_task({ summary, outputJson })\` again with the resolved result.

Do not undo other workers' merged changes.`;

/** The packet that wakes the Mission (Leader) session after a failure. */
export const buildLeaderEscalationPrompt = (input: {
  readonly attempts: number;
  readonly detail: string;
  readonly failedStage: string;
  readonly taskId: string;
  readonly taskKey: string;
  readonly taskTitle: string;
}): string => `# Orchestration needs a decision: task \`${input.taskKey}\`

- Task: \`${input.taskTitle}\` (\`${input.taskId}\`)
- Failed stage: \`${input.failedStage}\`
- Attempts: ${input.attempts}
- Last error: ${input.detail}

No worker is running for this task — the circuit breaker parked it, so the DAG cannot finish on its own. You are the orchestration Leader: decide, do not implement. Never code the task yourself in the Mission worktree — re-arm a worker instead. Before deciding, call \`orchestration_status\` to see the live task and attempt states.

Choose one:
- \`manage_task({ taskId: "${input.taskId}", action: "retry" })\` to re-run it once the approach or spec changed.
- \`manage_task({ taskId: "${input.taskId}", action: "split", subtasks: [...] })\` to replace it with smaller tasks.
- \`manage_task({ taskId: "${input.taskId}", action: "cancel", reason: "..." })\` when the work is no longer needed.

Decide once and let it run: re-checking is a new \`orchestration_status\` call — never call \`manage_task\` to refresh anything, and do not call retry repeatedly.`;

/** The packet that wakes the Leader when a worker asks or reports being stuck. */
export const buildLeaderQuestionPrompt = (input: {
  readonly kind: "question" | "stuck";
  readonly message: string;
  readonly taskId: string;
  readonly taskKey: string;
  readonly taskTitle: string;
}): string => `# Worker ${input.kind === "question" ? "question" : "escalation"} on task \`${input.taskKey}\`

- Task: \`${input.taskTitle}\` (\`${input.taskId}\`)

${input.message.trim()}

The worker is parked waiting for your reply — it is not running and holds no concurrency slot. You are the orchestration Leader: decide, do not implement; never code the task yourself in the Mission worktree. Before replying, call \`orchestration_status\` to see the live task and attempt states.

Reply with \`message_worker({ taskId: "${input.taskId}", mode: "reply", message: "..." })\` to resume the worker, or \`mode: "steer"\` to redirect it.`;

const renderEntryList = (entries: readonly string[], empty: string): string =>
  entries.length === 0
    ? `- ${empty}`
    : entries.map((entry) => `- \`${entry}\``).join("\n");

/**
 * The Intervention Brief that wakes the Leader when the watchdog flags a
 * worker, short enough to read in one glance and pointed at the two tools that
 * actually fix the attempt.
 */
export const buildInterventionBriefPrompt = (input: {
  readonly outOfScopePaths: readonly string[];
  readonly reason: string;
  readonly recentErrors: readonly string[];
  readonly summary: string;
  readonly taskId: string;
  readonly taskKey: string;
  readonly taskTitle: string;
  /** Attempt status at wake time; `running` means the worker is still live. */
  readonly workerStatus: string;
  readonly workerWorkspaceId: string;
}): string => {
  const workerLive = input.workerStatus === "running";
  const statusLine = workerLive
    ? `- Worker status: \`running\` — worker \`${input.workerWorkspaceId}\` is STILL live in its own worktree right now.`
    : "- No worker is running for this task (attempt already settled).";
  const ownershipLine = workerLive
    ? "Do NOT implement the task yourself and do NOT edit its files in the Mission worktree — the running worker owns the code, and uncommitted Mission-worktree edits conflict with its merge."
    : "Do NOT implement the task yourself in the Mission worktree — re-arm a worker instead.";
  const steerLine = workerLive
    ? `- \`message_worker({ taskId: "${input.taskId}", message: "...", mode: "steer" })\` to push a correction into the running turn; the watchdog then gets a fresh budget.`
    : "";
  const actionLines = workerLive
    ? [
        steerLine,
        `- \`manage_task({ taskId: "${input.taskId}", action: "cancel", reason: "..." })\` to drop the attempt — retry is refused while the worker is live.`,
      ]
    : [
        steerLine,
        `- \`manage_task({ taskId: "${input.taskId}", action: "cancel", reason: "..." })\` to drop the attempt, or \`action: "retry"\` to start it over.`,
      ]
        .filter((line) => line.length > 0)
        .join("\n");
  return `# Intervention brief for task \`${input.taskKey}\`

The struggle watchdog flagged worker \`${input.workerWorkspaceId}\` on task \`${input.taskTitle}\` (\`${input.taskId}\`).

- Reason: \`${input.reason}\`
${statusLine}
- ${input.summary}
- Recent errors:
${renderEntryList(input.recentErrors, "none recorded")}
- Out-of-scope edits:
${renderEntryList(input.outOfScopePaths, "none recorded")}

Before doing anything, call \`orchestration_status\` to see the live worker and task states. ${ownershipLine}

Redirect the attempt instead of restarting it:
${actionLines}`;
};

/** The newest silence long enough to mean an attempt is still streaming. */
const ATTEMPT_STREAMING_WINDOW_MS = 120_000;

/** Seconds since the last evidence of life, or null when the row carries none. */
const idleSeconds = (
  attempt: OrchestrationAttemptRow,
  now: number
): number | null => {
  const stamp = attempt.heartbeatAt ?? attempt.updatedAt ?? attempt.startedAt;
  const parsed = parseIsoMs(stamp);
  if (parsed === 0) {
    return null;
  }
  return Math.max(0, Math.round((now - parsed) / 1000));
};

/**
 * What the attempt is doing, derived from status plus recent activity: a
 * `starting` worker is still preparing (worktree, codedb seed, install), a
 * `running` one has its turn dispatched, and recent output makes it streaming
 * rather than merely dispatched.
 */
const attemptPhase = (
  attempt: OrchestrationAttemptRow,
  idle: number | null
): string => {
  if (attempt.status === "starting") {
    return "preparing";
  }
  if (attempt.status === "parked") {
    return "parked";
  }
  return idle !== null && idle * 1000 < ATTEMPT_STREAMING_WINDOW_MS
    ? "streaming"
    : "dispatched";
};

/** How much silence is left before the reaper settles this attempt. */
const reapBudget = (
  status: OrchestrationAttemptRow["status"],
  idle: number
): string => {
  const deadlineMs =
    status === "starting"
      ? STARTING_ATTEMPT_DEADLINE_MS
      : RUNNING_ATTEMPT_DEADLINE_MS;
  const remaining = Math.round(deadlineMs / 1000) - idle;
  return remaining <= 0 ? "reaps now" : `reaps in ${remaining}s`;
};

/** A wake brief carries its own delivery ledger; it is not Leader progress. */
const isWakeBrief = (message: OrchestrationMessageRow): boolean =>
  typeof message.metadataJson === "string" &&
  message.metadataJson.includes('"wake":true');

/** Idle age of a task's newest attempt, for the launchable-but-waiting line. */
const latestIdleSeconds = (
  snapshot: OrchestrationRunSnapshot,
  taskId: string,
  now: number
): number | null => {
  let newest: OrchestrationAttemptRow | null = null;
  for (const attempt of snapshot.attempts) {
    if (attempt.taskId !== taskId) {
      continue;
    }
    if (newest === null || attempt.attemptNumber > newest.attemptNumber) {
      newest = attempt;
    }
  }
  return newest === null ? null : idleSeconds(newest, now);
};

/** Why a `ready`/`pending` task has no worker, in the terms the Leader acts on. */
const readyReason = (
  task: OrchestrationTaskRow,
  snapshot: OrchestrationRunSnapshot,
  waiting: readonly string[],
  now: number
): string => {
  if (waiting.length > 0) {
    return `waiting on: ${waiting.join(", ")} — it cannot start until those complete`;
  }
  if (!SCHEDULABLE_RUN_STATUSES.includes(snapshot.run.status)) {
    return `ready but not launching: the run is ${snapshot.run.status}, so nothing schedules it`;
  }
  const running = snapshot.attempts.filter(
    (attempt) => attempt.status === "starting" || attempt.status === "running"
  ).length;
  if (running >= snapshot.run.maxConcurrent) {
    return `ready but not launching: every slot is taken (${running}/${snapshot.run.maxConcurrent})`;
  }
  const idle = latestIdleSeconds(snapshot, task.id, now);
  return idle === null
    ? "ready and launchable: the next scheduling pass claims it"
    : `ready and launchable: the next scheduling pass claims it (last activity ${idle}s ago)`;
};

/**
 * The `orchestration_status` report: the Leader's read-only eyes on its own
 * run. Every line states a fact and its source, because a Leader that reads
 * "RUNNING right now" off a stale row concludes a dead worker is alive (and
 * the reverse) — the exact judgement the worker incident turned on.
 * Null means no run exists.
 */
export const buildOrchestrationStatusReport = (
  snapshot: OrchestrationRunSnapshot | null
): string => {
  if (snapshot === null) {
    return "no active orchestration run";
  }
  const now = Date.now();
  const latestAttempt = new Map<string, OrchestrationAttemptRow>();
  const liveByTask = new Map<string, OrchestrationAttemptRow[]>();
  for (const attempt of snapshot.attempts) {
    const known = latestAttempt.get(attempt.taskId);
    if (known === undefined || attempt.attemptNumber > known.attemptNumber) {
      latestAttempt.set(attempt.taskId, attempt);
    }
    if (["starting", "running", "parked"].includes(attempt.status)) {
      const live = liveByTask.get(attempt.taskId) ?? [];
      live.push(attempt);
      liveByTask.set(attempt.taskId, live);
    }
  }
  // Latest progress line per attempt: a launch is visible ("bun install
  // (running)") instead of reading as a silent `starting`.
  const progressByAttempt = new Map<string, string>();
  for (const message of snapshot.messages) {
    if (message.kind === "progress" && message.attemptId !== null) {
      progressByAttempt.set(message.attemptId, message.body.slice(0, 120));
    }
  }
  const taskById = new Map(
    snapshot.tasks.map((task) => [task.id, task] as const)
  );
  const unmetDependencies = (taskId: string): string[] =>
    snapshot.edges
      .filter((edge) => edge.toTaskId === taskId)
      .flatMap((edge) => {
        const from = taskById.get(edge.fromTaskId);
        return from !== undefined && from.status !== "completed"
          ? [from.key]
          : [];
      });
  const taskLines: string[] = [];
  for (const task of snapshot.tasks) {
    taskLines.push(
      `- \`${task.key}\` (${task.title}): status=${task.status}, failures=${task.failureCount}/${task.maxRetries}`
    );
    const attempt = latestAttempt.get(task.id);
    if (attempt !== undefined) {
      // The row is evidence, not proof of liveness: say which it is.
      const idle = idleSeconds(attempt, now);
      const activity = idle === null ? "" : `, last activity ${idle}s ago`;
      taskLines.push(
        `  attempt row: ${attempt.status}${activity} (worker \`${attempt.workerWorkspaceId}\`, attempt #${attempt.attemptNumber})`
      );
      if (attempt.lastError !== null && attempt.lastError.length > 0) {
        taskLines.push(`  last error: ${attempt.lastError}`);
      }
    }
    for (const live of liveByTask.get(task.id) ?? []) {
      const idle = idleSeconds(live, now);
      const progress = progressByAttempt.get(live.id);
      const liveness =
        idle === null
          ? ""
          : `, idle: ${idle}s, ${reapBudget(live.status, idle)}`;
      taskLines.push(
        `  live attempt #${live.attemptNumber}: phase=${attemptPhase(live, idle)}${liveness}${progress === undefined ? "" : `, ${progress}`}`
      );
    }
    if (["ready", "pending"].includes(task.status)) {
      taskLines.push(
        `  ${readyReason(task, snapshot, unmetDependencies(task.id), now)}`
      );
    }
  }
  const running = snapshot.attempts.filter(
    (attempt) => attempt.status === "starting" || attempt.status === "running"
  ).length;
  const parked = snapshot.attempts.filter(
    (attempt) => attempt.status === "parked"
  ).length;
  const free = Math.max(0, snapshot.run.maxConcurrent - running);
  const messageLines = snapshot.messages
    .filter((message) => !isWakeBrief(message))
    .slice(-5)
    .map(
      (message) =>
        `- [${message.sender}/${message.kind}] ${message.body.slice(0, 200)}`
    );
  return [
    `Run: mode=${snapshot.run.mode}, status=${snapshot.run.status}, parked: ${parked} · free: ${free}/max: ${snapshot.run.maxConcurrent} (capacity counts starting+running)`,
    ...(snapshot.run.status === "interrupted" ? [INTERRUPTED_RUN_REFUSAL] : []),
    "Tasks:",
    ...taskLines,
    ...(messageLines.length === 0
      ? []
      : ["Recent run messages:", ...messageLines]),
  ].join("\n");
};

const matchesJsonType = (value: unknown, expected: string): boolean => {
  switch (expected) {
    case "array": {
      return Array.isArray(value);
    }
    case "boolean": {
      return typeof value === "boolean";
    }
    case "integer": {
      return typeof value === "number" && Number.isInteger(value);
    }
    case "null": {
      return value === null;
    }
    case "number": {
      return typeof value === "number";
    }
    case "object": {
      return (
        typeof value === "object" && value !== null && !Array.isArray(value)
      );
    }
    case "string": {
      return typeof value === "string";
    }
    default: {
      return true;
    }
  }
};

/**
 * Best-effort `outputSchemaJson` check: required keys plus the declared type of
 * every present property. Deeper JSON Schema validation stays out of scope; the
 * Leader still reviews the recorded artifact.
 */
export const validateTaskOutput = (
  task: OrchestrationTaskRow,
  output: Record<string, unknown> | undefined
): string | null => {
  const schemaJson = task.outputSchemaJson;
  if (schemaJson === null || schemaJson.trim().length === 0) {
    return null;
  }
  let schema: unknown;
  try {
    schema = JSON.parse(schemaJson);
  } catch {
    return `task "${task.key}" has an unreadable outputSchemaJson`;
  }
  if (typeof schema !== "object" || schema === null || Array.isArray(schema)) {
    return null;
  }
  const { properties, required, type } = schema as {
    readonly properties?: unknown;
    readonly required?: unknown;
    readonly type?: unknown;
  };
  if (typeof type === "string" && type !== "object") {
    return `outputSchemaJson for task "${task.key}" must describe a JSON object`;
  }
  if (output === undefined) {
    return `complete_task requires outputJson for task "${task.key}" (its outputSchemaJson declares one)`;
  }
  if (Array.isArray(required)) {
    const missing = required.filter(
      (key): key is string => typeof key === "string" && !(key in output)
    );
    if (missing.length > 0) {
      return `outputJson is missing required key(s) for task "${task.key}": ${missing.join(", ")}`;
    }
  }
  if (
    typeof properties === "object" &&
    properties !== null &&
    !Array.isArray(properties)
  ) {
    for (const [key, propertySchema] of Object.entries(properties)) {
      if (
        !(key in output) ||
        typeof propertySchema !== "object" ||
        propertySchema === null
      ) {
        continue;
      }
      const declared = (propertySchema as { readonly type?: unknown }).type;
      if (
        typeof declared === "string" &&
        !matchesJsonType(output[key], declared)
      ) {
        return `outputJson.${key} for task "${task.key}" must be ${declared}`;
      }
    }
  }
  return null;
};

export type ValidatedDagSpec =
  | {
      readonly ok: true;
      readonly tasks: readonly NormalizedTaskSpec[];
      readonly edges: readonly TaskEdgeInput[];
    }
  | { readonly ok: false; readonly message: string };

/**
 * Validates a Mission build DAG and returns either the normalized graph or the
 * exact message `transition_mission` / `approveBuild` report as
 * `invalid_input`.
 */
export const validateDagSpec = (
  tasks: readonly TaskSpecInput[],
  edges: readonly TaskEdgeInput[] = []
): ValidatedDagSpec => {
  try {
    const dag = validateDagGraph(tasks, edges);
    return { edges: dag.edges, ok: true, tasks: dag.tasks };
  } catch (error) {
    return {
      message: error instanceof Error ? error.message : String(error),
      ok: false,
    };
  }
};

/** Fallback single-worker DAG used when `dag` mode has no explicit tasks. */
export const dagFromSpecSummary = (
  specSummary: string
): readonly TaskSpecInput[] => [
  { description: specSummary, key: "build", role: "worker", title: "Build" },
];

/** Overlap warning `max` mode carries into the run and the wire task. */
export const buildOwnedPathOverlapWarning = (
  overlaps: readonly OwnedPathOverlap[]
): string | null => {
  if (overlaps.length === 0) {
    return null;
  }
  return [
    "## Owned-path overlap warning",
    "These tasks claim overlapping paths, so their slices can only merge through `wire-integrate`:",
    ...overlaps.map(
      (overlap) =>
        `- \`${overlap.aKey}\` and \`${overlap.bKey}\` both claim \`${overlap.overlap}\``
    ),
  ].join("\n");
};

const buildWireTaskDescription = (input: {
  readonly leafKeys: readonly string[];
  readonly missionBranch: string;
  readonly overlapWarning: string | null;
}): string => {
  const lines = [
    `Final integration pass: every slice below merged into \`${input.missionBranch}\`, so make the branch cohere again.`,
    "",
    "Slices you integrate:",
    input.leafKeys.length === 0
      ? "- (no upstream slice recorded)"
      : input.leafKeys.map((key) => `- \`${key}\``).join("\n"),
    "",
    "1. Read the upstream artifacts for the exact files each slice touched.",
    "2. Run the repo typecheck/build from this worktree and fix the cross-slice seams the parallel workers left behind (imports, barrels, shared types, duplicated helpers).",
    "3. Keep every slice's behaviour; do not revert another worker's work.",
    "4. Commit, then call `complete_task` so the Mission can move to Review.",
  ];
  if (input.overlapWarning !== null) {
    lines.push("", input.overlapWarning);
  }
  return lines.join("\n");
};

/** Worker slices nothing else depends on: the wire task integrates exactly those. */
const leafWorkerKeys = (
  tasks: readonly TaskSpecInput[],
  edges: readonly TaskEdgeInput[]
): readonly string[] => {
  const withOutgoing = new Set(edges.map((edge) => edge.fromKey.trim()));
  return tasks
    .filter((task) => (task.role ?? DEFAULT_TASK_ROLE) === DEFAULT_TASK_ROLE)
    .map((task) => task.key.trim())
    .filter((key) => !withOutgoing.has(key));
};

/** The graph `max` mode actually persists. */
export interface MaxGraphAugmentation {
  readonly edges: readonly TaskEdgeInput[];
  readonly overlapWarning: string | null;
  readonly tasks: readonly TaskSpecInput[];
  /** Key of the wire task the run finishes with, or null when it has none. */
  readonly wireTaskKey: string | null;
}

/**
 * `max` contract-first augmentation: keep the caller's DAG, append one final
 * `wire` task depending on every leaf worker slice when the caller supplied
 * none, and carry the owned-path overlap warning into the wire task so the
 * integration pass knows which slices collide.
 */
export const augmentMaxGraph = (input: {
  readonly edges: readonly TaskEdgeInput[];
  readonly missionBranch: string;
  readonly tasks: readonly TaskSpecInput[];
}): MaxGraphAugmentation => {
  const overlapWarning = buildOwnedPathOverlapWarning(
    detectOverlappingOwnedPaths(input.tasks)
  );
  const existingWire = input.tasks.find(
    (task) => (task.role ?? DEFAULT_TASK_ROLE) === WIRE_ROLE
  );

  if (existingWire !== undefined) {
    const tasks =
      overlapWarning === null
        ? input.tasks
        : input.tasks.map((task) =>
            task.key === existingWire.key
              ? {
                  ...task,
                  description: `${task.description.trim()}\n\n${overlapWarning}`,
                }
              : task
          );
    return {
      edges: input.edges,
      overlapWarning,
      tasks,
      wireTaskKey: existingWire.key.trim(),
    };
  }

  const leafKeys = leafWorkerKeys(input.tasks, input.edges);
  if (leafKeys.length < 2) {
    return {
      edges: input.edges,
      overlapWarning,
      tasks: input.tasks,
      wireTaskKey: null,
    };
  }

  const wireTask: TaskSpecInput = {
    description: buildWireTaskDescription({
      leafKeys,
      missionBranch: input.missionBranch,
      overlapWarning,
    }),
    key: WIRE_TASK_KEY,
    role: WIRE_ROLE,
    title: "Wire · Integrate",
  };
  const edges: readonly TaskEdgeInput[] = [
    ...input.edges,
    ...leafKeys.map((fromKey) => ({
      fromKey,
      kind: "depends_on" as const,
      toKey: WIRE_TASK_KEY,
    })),
  ];
  return {
    edges,
    overlapWarning,
    tasks: [...input.tasks, wireTask],
    wireTaskKey: WIRE_TASK_KEY,
  };
};

/** Worker workspace id: one deterministic row per task attempt. */
export const workerWorkspaceIdFor = (
  missionWorkspaceId: string,
  taskKey: string,
  attemptNumber: number
): string => `${missionWorkspaceId}:w:${taskKey}:${attemptNumber}`;

/**
 * Phase 2 orchestration coordinator the `ChatHub` drives: it spawns worker
 * workspaces, merges their branches, parks/resumes workers, and recovers the
 * DAG after a restart.
 */
export interface DagScheduler {
  /** True when `workspaceId` is a worker workspace this scheduler drives. */
  readonly isWorkerWorkspace: (workspaceId: string) => boolean;
  /**
   * Marks the workspace's claimed attempt `running` at the moment a real turn
   * starts for it. The hub calls this from `startTurn`, so a queued prompt only
   * counts as dispatched once it is actually delivered.
   */
  readonly markWorkerDispatched: (workerWorkspaceId: string) => boolean;
  /** Newest run of a Mission (any status), for the Orchestrator projection. */
  readonly snapshotForMission: (
    missionWorkspaceId: string
  ) => OrchestrationRunSnapshot | null;
  readonly startDagRun: (
    input: StartDagRunInput
  ) => Effect.Effect<OrchestrationRunRow, MissionError>;
  readonly scheduleReadyTasks: (
    runId: string
  ) => Effect.Effect<readonly string[], MissionError>;
  readonly handleCompleteTask: (input: {
    readonly workerWorkspaceId: string;
    readonly summary: string;
    readonly outputJson?: Record<string, unknown> | undefined;
  }) => Effect.Effect<DagSchedulerResult, MissionError>;
  readonly handleWorkerTurnEndedWithoutCompletion: (
    workerWorkspaceId: string,
    errorText?: string
  ) => Effect.Effect<void>;
  readonly handleMessageLeader: (input: {
    readonly workerWorkspaceId: string;
    readonly kind: "question" | "stuck" | "progress";
    readonly message: string;
  }) => Effect.Effect<DagSchedulerResult, MissionError>;
  /** Worker → scheduler: replace this attempt's Work Slice **Todos**. */
  readonly updateWorkerTodos: (input: {
    readonly workerWorkspaceId: string;
    readonly todos: readonly TaskTodoItemDto[];
  }) => Effect.Effect<readonly TaskTodoItemDto[], MissionError>;
  readonly handleMessageWorker: (input: {
    readonly missionId: string;
    readonly taskId: string;
    readonly message: string;
    readonly mode?: "reply" | "steer" | undefined;
  }) => Effect.Effect<DagSchedulerResult, MissionError>;
  readonly handleManageTask: (input: {
    readonly missionId: string;
    readonly taskId: string;
    readonly action: "cancel" | "retry" | "split";
    readonly reason?: string | undefined;
    readonly subtasks?: readonly TaskSpecInput[] | undefined;
  }) => Effect.Effect<DagSchedulerResult, MissionError>;
  /**
   * Human-triggered recovery (`workspace.resume`): a run left wedged by
   * failed/circuit-broken tasks never reschedules on its own, so every
   * `failed` task is reset to `ready` and the scheduler runs again.
   */
  readonly resumeRun: (missionWorkspaceId: string) => Effect.Effect<void>;
  readonly drainReviewHandoffs: () => Effect.Effect<void>;
  readonly recoverActiveRunsOnStartup: (epoch?: string) => Effect.Effect<void>;
  /** Feeds one normalized ACP tool event of a live worker into the watchdog. */
  readonly handleWatchdogToolEvent: (
    workerWorkspaceId: string,
    event: WatchdogToolEvent
  ) => Effect.Effect<void>;
  /** Marks watchdog activity for streamed worker output. */
  readonly handleWatchdogOutput: (
    workerWorkspaceId: string
  ) => Effect.Effect<void>;
  /** Pauses/resumes the inactivity timer around a permission wait. */
  readonly handleWatchdogPermissionWait: (
    workerWorkspaceId: string,
    waiting: boolean
  ) => Effect.Effect<void>;
  /** Inactivity sweep the `ChatHub` timer runs on a clean interval. */
  readonly sweepInactivity: () => Effect.Effect<void>;
  /**
   * A human cancelled this worker turn (`chat.cancel`), which is not a worker
   * defect: the attempt settles `cancelled`, the task is not charged a failure,
   * and the slot is re-scheduled so a fresh worker can take the slice.
   */
  readonly handleUserCancelledWorkerTurn: (
    workerWorkspaceId: string
  ) => Effect.Effect<void>;
  /**
   * Consequences of the reaper: stop each reaped attempt's harness, release its
   * workspace, record the reap, re-project the run, reschedule, and wake the
   * Leader when the freed task is wedged with no worker.
   */
  readonly handleReapedAttempts: (
    reaped: readonly ReapedAttempt[]
  ) => Effect.Effect<void>;
}

/**
 * Builds one `DagScheduler` over a Mission-scoped `OrchestrationStore`: the
 * returned service is the whole Phase 2 coordinator the `ChatHub` drives.
 */
export const createDagScheduler = (
  options: DagSchedulerOptions
): DagScheduler => {
  const { store } = options;
  const { db } = options;
  const { callbacks } = options;
  /**
   * One writer at a time in the Mission's worktree: merges, and the spec/contract
   * commits that share this registry, never race on the same checkout.
   */
  const mergeLock = (missionWorkspaceId: string): Semaphore.Semaphore =>
    missionWorktreeLock(missionWorkspaceId);
  /** Worker workspaces this scheduler drives (cheap guard for `endTurn`). */
  const workerWorkspaces = new Set<string>();
  /** True when `workspaceId` is a worker workspace this scheduler drives. */
  const isWorkerWorkspace = (workspaceId: string): boolean =>
    workerWorkspaces.has(workspaceId);
  /** workerWorkspaceId -> the claimed attempt waiting for its first real turn. */
  const dispatchAttempts = new Map<string, string>();
  /**
   * Called by the hub when `startTurn` actually creates a turn for a worker
   * workspace. A queued prompt keeps its attempt `starting` until this fires,
   * so "running" means "a harness turn exists", not "a prompt was accepted".
   */
  const markWorkerDispatched = (workerWorkspaceId: string): boolean => {
    const attemptId = dispatchAttempts.get(workerWorkspaceId);
    if (attemptId === undefined) {
      return false;
    }
    dispatchAttempts.delete(workerWorkspaceId);
    const outcome = store.markAttemptDispatched(attemptId);
    if ("applied" in outcome) {
      return true;
    }
    if (outcome.reason === "settled") {
      // The attempt was closed between the claim and its first turn (a reaper,
      // a recovery pass, a cancel). The prompt still went out, so the loss has
      // to reach the run history instead of only the server log.
      logFor("dag-scheduler").info({
        event: "launch.dispatch.settled",
        attemptId,
        workerWorkspaceId,
      });
      recordLaunchLostItsAttempt(attemptId);
      return false;
    }
    logFor("dag-scheduler").info({
      event: "launch.dispatch.stale",
      attemptId,
      workerWorkspaceId,
    });
    return false;
  };

  /** Durable note for a launch whose attempt was settled before its first turn. */
  const recordLaunchLostItsAttempt = (attemptId: string): void => {
    const attempt = db
      .select()
      .from(orchestrationAttempts)
      .where(eq(orchestrationAttempts.id, attemptId))
      .get();
    if (attempt === undefined) {
      return;
    }
    const task = db
      .select()
      .from(orchestrationTasks)
      .where(eq(orchestrationTasks.id, attempt.taskId))
      .get();
    if (task === undefined) {
      return;
    }
    const run = db
      .select()
      .from(orchestrationRuns)
      .where(eq(orchestrationRuns.id, task.runId))
      .get();
    if (run === undefined) {
      return;
    }
    store.recordMessage({
      attemptId: attempt.id,
      body: `launch lost its attempt to a settlement race (attempt #${attempt.attemptNumber} is ${attempt.status}); its worker turn started anyway and its report will be refused`,
      generation: run.consumerGeneration,
      kind: "progress",
      runId: run.id,
      sender: "leader",
      taskId: task.id,
    });
  };
  /** Tasks whose claimed attempt has a preparation fiber in flight. */
  const launchInFlight = new Set<string>();
  /** One scheduling pass per run, so two callers never claim the same task. */
  const schedulerLock = Effect.runSync(makeKeyedLock<string>());
  /** One resume per Mission, so two resumes never reset each other's tasks. */
  const resumeLock = Effect.runSync(makeKeyedLock<string>());
  /** Scope claimed attempts' slow preparation forks onto. */
  const { prepareScope } = options;
  /** How long a launch waits for boot recovery before proceeding anyway. */
  const RECOVERY_GATE_TIMEOUT_MS = 60_000;

  /**
   * Waits for boot recovery before claiming a launch or starting a run.
   *
   * Recovery settles the attempts a crash left behind; a launch that lands
   * inside it can be settled by it (the epoch fence only records the fact). The
   * wait is bounded because a recovery that hangs must not wedge the scheduler:
   * every settlement it performs is a compare-and-set, so proceeding late is
   * safe, and the timeout is logged instead of hidden.
   */
  const awaitRecoveryGate = (): Effect.Effect<void> => {
    const gate = options.recoveryGate;
    if (gate === undefined) {
      return Effect.void;
    }
    return Effect.promise(() => gate.wait()).pipe(
      Effect.timeoutOrElse({
        duration: Duration.millis(RECOVERY_GATE_TIMEOUT_MS),
        orElse: () =>
          Effect.sync(() => {
            logFor("dag-scheduler").info({
              event: "recovery.gate_timeout",
              timeoutMs: RECOVERY_GATE_TIMEOUT_MS,
            });
          }),
      })
    );
  };

  /**
   * Runs an effect for its side effects only, logging the failure instead of
   * dropping it: `Effect.ignore` hid exactly the errors this overhaul needs
   * visible.
   */
  const logSchedulerError =
    (label: string, runId: string) =>
    <A, E, R>(effect: Effect.Effect<A, E, R>): Effect.Effect<void, never, R> =>
      effect.pipe(
        Effect.catchCause((cause) =>
          Effect.sync(() => {
            logFor("dag-scheduler").info({
              event: `${label}.failed`,
              cause: String(cause),
              runId,
            });
          })
        ),
        Effect.asVoid
      );

  /** Newest run of a Mission (any status), for the Orchestrator projection. */
  const snapshotForMission = (
    missionWorkspaceId: string
  ): OrchestrationRunSnapshot | null => {
    const run = db
      .select()
      .from(orchestrationRuns)
      .where(eq(orchestrationRuns.missionWorkspaceId, missionWorkspaceId))
      .orderBy(desc(orchestrationRuns.createdAt), desc(sql`rowid`))
      .get();
    return run === undefined ? null : store.getRunSnapshot(run.id);
  };

  const deliveringReview = new Set<string>();
  const deferredReview = new Set<string>();
  const drainReviewHandoffs = (): Effect.Effect<void> =>
    Effect.gen(function* drainReviews() {
      store.repairCompletedRuns();
      for (const runId of store.pendingReviewRuns()) {
        if (deliveringReview.has(runId)) {
          continue;
        }
        deliveringReview.add(runId);
        try {
          const run = requireRun(runId);
          if (snapshotForMission(run.missionWorkspaceId)?.run.id !== runId) {
            store.acceptReview(runId);
            continue;
          }
          yield* callbacks.requestVerify(run.missionWorkspaceId, runId).pipe(
            Effect.tap((result) =>
              Effect.sync(() => {
                if (result === "deferred" && !deferredReview.has(runId)) {
                  deferredReview.add(runId);
                  logFor("dag-scheduler").info({
                    event: "review.deferred",
                    runId,
                    missionWorkspaceId: run.missionWorkspaceId,
                  });
                }
                if (result !== "deferred") {
                  deferredReview.delete(runId);
                  store.acceptReview(runId);
                  logFor("dag-scheduler").info({
                    event: `review.${result}`,
                    runId,
                  });
                }
              })
            ),
            Effect.catchCause(() =>
              Effect.sync(() => {
                const exhausted = store.delayFailedReview(runId);
                logFor("dag-scheduler").error({
                  event: "review.delivery_failed",
                  runId,
                  exhausted,
                });
                const task = store.getRunSnapshot(runId)?.tasks[0];
                if (exhausted && task !== undefined) {
                  store.recordMessage({
                    body: "Automatic review delivery failed three times. Inspect the Mission and request verification manually; do not retry merged workers.",
                    generation: run.consumerGeneration,
                    kind: "progress",
                    runId,
                    sender: "watchdog",
                    taskId: task.id,
                  });
                }
              })
            )
          );
        } finally {
          deliveringReview.delete(runId);
        }
      }
    });

  const watchdog = options.watchdog ?? new StruggleWatchdog();
  /** workerWorkspaceId -> the attempt the watchdog currently tracks. */
  const watchdogAttempts = new Map<string, string>();
  /** Last heartbeat write per attempt, so streaming output stays cheap. */
  const lastHeartbeatWrite = new Map<string, number>();

  /** Starts watchdog tracking for one freshly spawned worker attempt. */
  const registerWatchdogAttempt = (input: {
    readonly attemptId: string;
    readonly task: OrchestrationTaskRow;
    readonly workerWorkspaceId: string;
  }): void => {
    watchdog.registerAttempt({
      attemptId: input.attemptId,
      ownedPaths: parseStringArray(input.task.ownedPathsJson),
      taskId: input.task.id,
      workerWorkspaceId: input.workerWorkspaceId,
    });
    watchdogAttempts.set(input.workerWorkspaceId, input.attemptId);
  };

  /** Stops watchdog tracking once a worker attempt settled or was cancelled. */
  const clearWatchdogAttempt = (workerWorkspaceId: string): void => {
    const attemptId = watchdogAttempts.get(workerWorkspaceId);
    if (attemptId === undefined) {
      return;
    }
    watchdog.clearAttempt(attemptId);
    watchdogAttempts.delete(workerWorkspaceId);
    lastHeartbeatWrite.delete(attemptId);
  };

  /**
   * Records that a worker attempt is alive. The reaper settles an attempt whose
   * row has gone silent past its deadline, so this must run on any real sign of
   * life. Writes are throttled: output arrives in chunks, and one row write per
   * chunk would be far more SQLite traffic than the deadline granularity needs.
   */
  const recordHeartbeat = (attemptId: string): void => {
    const currentMs = Date.now();
    const last = lastHeartbeatWrite.get(attemptId);
    if (
      last !== undefined &&
      currentMs - last < ATTEMPT_HEARTBEAT_INTERVAL_MS
    ) {
      return;
    }
    lastHeartbeatWrite.set(attemptId, currentMs);
    try {
      store.touchAttemptHeartbeat(attemptId);
    } catch (error) {
      // A heartbeat is advisory; never let a store hiccup break the turn.
      logFor("dag-scheduler").info({
        event: "heartbeat.failed",
        attemptId,
        error: String(error),
      });
    }
  };

  /**
   * Writes a Leader brief durably, then wakes the Leader.
   *
   * The row is the source of truth: it stays `pending` until the hub confirms a
   * turn received the brief, so a restart redrives whatever the Leader never
   * saw (review M6). A wake that fails to start is logged and left pending for
   * that redrive instead of vanishing with the process.
   */
  const wakeLeaderDurably = (input: {
    readonly attemptId?: string | null;
    readonly prompt: string;
    readonly run: OrchestrationRunRow;
    readonly task: OrchestrationTaskRow;
  }): Effect.Effect<void> => {
    const wake = store.recordPendingWake({
      attemptId: input.attemptId ?? null,
      body: input.prompt,
      generation: input.run.consumerGeneration,
      runId: input.run.id,
      taskId: input.task.id,
    });
    return callbacks
      .wakeLeader(input.run.missionWorkspaceId, input.prompt, {
        wakeId: wake.id,
      })
      .pipe(
        Effect.catchCause((cause) =>
          Effect.sync(() => {
            logFor("dag-scheduler").info({
              event: "leader.wake.failed",
              cause: String(cause),
              missionWorkspaceId: input.run.missionWorkspaceId,
              taskKey: input.task.key,
              wakeId: wake.id,
            });
          })
        )
      );
  };

  /**
   * Turns one `WatchdogAlert` into the three durable effects the Leader needs:
   * an `orchestration_messages` row, a `mission.orchestration.updated`
   * broadcast with the `struggling` health, and an Intervention Brief that
   * wakes the Leader so it can `message_worker({ mode: "steer" })`.
   */
  const emitWatchdogAlert = (alert: WatchdogAlert): Effect.Effect<void> =>
    Effect.gen(function* emitWatchdogAlert() {
      const attempt = db
        .select()
        .from(orchestrationAttempts)
        .where(eq(orchestrationAttempts.id, alert.attemptId))
        .get();
      if (attempt === undefined) {
        return;
      }
      const task = requireTask(attempt.taskId);
      const run = requireRun(task.runId);
      logFor("dag-scheduler").info({
        event: "watchdog.alert",
        attemptId: attempt.id,
        reason: alert.reason,
        summary: alert.summary,
        taskId: task.id,
        workerWorkspaceId: alert.workerWorkspaceId,
      });
      store.recordMessage({
        attemptId: attempt.id,
        body: alert.snapshotAlert,
        generation: run.consumerGeneration,
        kind: "watchdog_alert",
        metadataJson: JSON.stringify({
          outOfScopePaths: alert.outOfScopePaths,
          reason: alert.reason,
          recentErrors: alert.recentErrors,
          summary: alert.summary,
        }),
        runId: run.id,
        sender: "watchdog",
        taskId: task.id,
      });
      yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
      yield* wakeLeaderDurably({
        attemptId: attempt.id,
        prompt: buildInterventionBriefPrompt({
          outOfScopePaths: alert.outOfScopePaths,
          reason: alert.reason,
          recentErrors: alert.recentErrors,
          summary: alert.summary,
          taskId: task.id,
          taskKey: task.key,
          taskTitle: task.title,
          workerStatus: attempt.status,
          workerWorkspaceId: alert.workerWorkspaceId,
        }),
        run,
        task,
      });
    });

  /** Feeds one ACP tool frame of a worker into its attempt's health record. */
  const handleWatchdogToolEvent = (
    workerWorkspaceId: string,
    event: WatchdogToolEvent
  ): Effect.Effect<void> => {
    const attemptId = watchdogAttempts.get(workerWorkspaceId);
    if (attemptId === undefined) {
      return Effect.void;
    }
    recordHeartbeat(attemptId);
    const alert = watchdog.recordToolEvent(attemptId, event);
    return alert === null ? Effect.void : emitWatchdogAlert(alert);
  };

  /** Streamed worker output clears the inactivity latch and timer. */
  const handleWatchdogOutput = (
    workerWorkspaceId: string
  ): Effect.Effect<void> => {
    const attemptId = watchdogAttempts.get(workerWorkspaceId);
    if (attemptId !== undefined) {
      recordHeartbeat(attemptId);
      watchdog.recordOutputActivity(attemptId);
    }
    return Effect.void;
  };

  /** A blocked permission prompt is not struggle, so the idle timer pauses. */
  const handleWatchdogPermissionWait = (
    workerWorkspaceId: string,
    waiting: boolean
  ): Effect.Effect<void> => {
    const attemptId = watchdogAttempts.get(workerWorkspaceId);
    if (attemptId !== undefined) {
      recordHeartbeat(attemptId);
      watchdog.setWaitingForPermission(attemptId, waiting);
    }
    return Effect.void;
  };

  /** One inactivity sweep over every live worker attempt. */
  const sweepInactivity = (): Effect.Effect<void> =>
    Effect.gen(function* sweepInactivity() {
      for (const attemptId of [...watchdogAttempts.values()]) {
        const alert = watchdog.checkInactivity(attemptId);
        if (alert !== null) {
          yield* emitWatchdogAlert(alert);
        }
      }
    });

  /**
   * A `max` run without a wire task still has to surface overlapping
   * `ownedPaths`, so the warning lands on the run's first task.
   */
  const recordRunOverlapWarning = (
    created: CreatedRunGraph,
    augmentation: MaxGraphAugmentation
  ): void => {
    if (
      augmentation.wireTaskKey !== null ||
      augmentation.overlapWarning === null
    ) {
      return;
    }
    const firstTaskId = created.taskIds.values().next().value;
    if (firstTaskId === undefined) {
      return;
    }
    store.recordMessage({
      body: augmentation.overlapWarning,
      generation: created.run.consumerGeneration,
      kind: "progress",
      metadataJson: JSON.stringify({
        overlapWarning: augmentation.overlapWarning,
      }),
      runId: created.run.id,
      sender: "leader",
      taskId: firstTaskId,
    });
  };

  /**
   * Persists the validated DAG, announces it, and fills every free worker slot
   * with the run's root tasks. `max` mode first augments the caller's graph
   * with the overlap warning and the final `wire-integrate` task.
   */
  const startDagRun = (
    input: StartDagRunInput
  ): Effect.Effect<OrchestrationRunRow, MissionError> =>
    Effect.gen(function* startDagRun() {
      yield* awaitRecoveryGate();
      const context = yield* callbacks.missionContext(input.missionId);
      if (context === null) {
        return yield* missionError(
          "unknown_mission",
          `unknown mission: ${input.missionId}`
        );
      }
      // Workers inherit the Mission spec through the branch: specify leaves
      // the spec files untracked in the Mission worktree, so commit them
      // before the first worker worktree is cut. A branch that cannot take
      // the commit fails the run start, which reopens the Approve to Build
      // gate instead of spawning spec-less workers.
      const specCommit = yield* mergeLock(input.missionId).withPermit(
        Effect.sync(() =>
          commitMissionSpecFiles({
            missionBranch: context.missionBranch,
            missionSlug: missionSlugFromId(input.missionId),
            missionWorktreePath: context.missionWorktreePath,
          })
        )
      );
      if (!specCommit.ok) {
        return yield* missionError(
          "contract_commit_failed",
          specCommit.message
        );
      }
      if (specCommit.committed) {
        logFor("dag-scheduler").info({
          event: "spec.commit",
          commitSha: specCommit.commitSha,
          missionWorkspaceId: input.missionId,
        });
      }
      const augmentation: MaxGraphAugmentation =
        input.mode === "max"
          ? augmentMaxGraph({
              edges: input.edges ?? [],
              missionBranch: context.missionBranch,
              tasks: input.tasks,
            })
          : {
              edges: input.edges ?? [],
              overlapWarning: null,
              tasks: input.tasks,
              wireTaskKey: null,
            };
      const graph = validateDagSpec(augmentation.tasks, augmentation.edges);
      if (!graph.ok) {
        return yield* missionError("invalid_input", graph.message);
      }
      const baseCommitSha = revParse(
        context.projectRoot,
        context.missionBranch
      );
      const created = store.createRunWithGraph({
        ...(baseCommitSha === null ? {} : { baseCommitSha }),
        edges: graph.edges,
        maxConcurrent: input.maxConcurrent ?? DEFAULT_MAX_CONCURRENT,
        missionWorkspaceId: input.missionId,
        mode: input.mode,
        tasks: graph.tasks,
        ...(input.contractSummary === undefined
          ? {}
          : { contractSummary: input.contractSummary }),
        ...(input.contractFiles === undefined
          ? {}
          : { contractFiles: input.contractFiles }),
      });
      recordRunOverlapWarning(created, augmentation);
      yield* callbacks.broadcastOrchestration(input.missionId);
      yield* scheduleReadyTasks(created.run.id).pipe(
        logSchedulerError("schedule", created.run.id)
      );
      return created.run;
    });

  /**
   * Claims every `ready` task that fits under `run.maxConcurrent`, then forks
   * each claim's slow preparation so one worker's install never blocks the
   * pass. One pass per run runs at a time, and the ready list is re-read on
   * every iteration: a launch is never started from a stale snapshot. A task
   * whose claim is refused for anything but capacity ends the pass — the claim
   * is the only authority on whether it may launch — while a capacity refusal
   * only skips that task, so one full slot never hides a sibling that fits.
   */
  const scheduleReadyTasks = (
    runId: string
  ): Effect.Effect<readonly string[], MissionError> =>
    schedulerLock.withLock(
      runId,
      Effect.gen(function* schedulePass() {
        const run = requireRun(runId);
        if (!SCHEDULABLE_RUN_STATUSES.includes(run.status)) {
          return [];
        }
        const started: string[] = [];
        const revived = yield* resumeInterruptedAttempts(run);
        if (revived === null) {
          return started;
        }
        started.push(...revived);
        /**
         * Tasks this pass already had refused. A capacity refusal must not end
         * the pass — a sibling may still fit, or a slot may free mid-pass — but
         * the refused task must not be retried forever inside it.
         */
        const refused = new Set<string>();
        // `countRunningAttempts` already counts the attempts this pass claimed
        // (`starting` holds a slot), so it is the whole capacity accounting.
        while (store.countRunningAttempts(runId) < run.maxConcurrent) {
          const task = store
            .listReadyTasks(runId)
            .find(
              (candidate) =>
                !(launchInFlight.has(candidate.id) || refused.has(candidate.id))
            );
          if (task === undefined) {
            break;
          }
          const outcome = yield* claimLaunch(run, task);
          if ("claimed" in outcome) {
            launchInFlight.add(task.id);
            yield* forkPrepare(outcome.claimed);
            started.push(task.id);
            continue;
          }
          if (outcome.refused === "capacity") {
            // Capacity is the one refusal a sibling can still change: skip this
            // task and let the loop re-read the ready list.
            refused.add(task.id);
            continue;
          }
          break;
        }
        return started;
      })
    );

  /**
   * Settles one attempt through the store's compare-and-set. `null` means a
   * sibling path already settled it — an expected outcome after the claim
   * guards, so it is logged instead of surfaced to the Leader.
   */
  const settleAttemptFailureOrConflict = (
    input: RecordAttemptFailureInput,
    context: Record<string, unknown>
  ): AttemptFailureOutcome | null => {
    try {
      return store.recordAttemptFailure(input);
    } catch (error) {
      if (!(error instanceof LifecycleConflictError)) {
        throw error;
      }
      logFor("dag-scheduler").info({
        event: "settle.conflict",
        attemptId: input.attemptId,
        reason: error.message,
        ...context,
      });
      return null;
    }
  };

  /** Same guard for `complete_task`: `null` means the attempt already settled. */
  const completeTaskOrConflict = (
    input: CompleteTaskInput
  ): CompleteTaskOutcome | null => {
    try {
      return store.completeTaskAndPromote(input);
    } catch (error) {
      if (!(error instanceof LifecycleConflictError)) {
        throw error;
      }
      logFor("dag-scheduler").info({
        event: "settle.conflict",
        attemptId: input.attemptId,
        reason: error.message,
        stage: "complete_task",
        taskId: input.taskId,
      });
      return null;
    }
  };

  /**
   * `complete_task`: validates the worker's output, merges its branch under the
   * per-Mission mutex, promotes downstream tasks, and hands the Mission to
   * Adversarial Review once every non-verify task is done.
   */
  const handleCompleteTask = (input: {
    readonly workerWorkspaceId: string;
    readonly summary: string;
    readonly outputJson?: Record<string, unknown> | undefined;
  }): Effect.Effect<DagSchedulerResult, MissionError> =>
    Effect.gen(function* handleCompleteTask() {
      const attempt = activeAttemptForWorker(input.workerWorkspaceId);
      if (attempt === null) {
        return yield* missionError(
          "invalid_input",
          `no running orchestration attempt for ${input.workerWorkspaceId}`
        );
      }
      const task = requireTask(attempt.taskId);
      const invalidOutput = validateTaskOutput(task, input.outputJson);
      if (invalidOutput !== null) {
        return yield* missionError("invalid_input", invalidOutput);
      }
      const run = requireRun(task.runId);
      const context = yield* callbacks.missionContext(run.missionWorkspaceId);
      if (context === null) {
        return yield* missionError(
          "unknown_mission",
          `unknown mission: ${run.missionWorkspaceId}`
        );
      }

      const baseCommitSha =
        run.baseCommitSha ??
        revParse(context.projectRoot, context.missionBranch) ??
        "";
      // The merge leaves SQLite before it settles, so it is bracketed by a
      // durable marker: boot recovery resolves a crash inside this window
      // against git instead of failing (and re-running) a merge that landed.
      store.markAttemptIntegrationStarted(attempt.id);
      const integrated = yield* mergeLock(run.missionWorkspaceId).withPermit(
        Effect.sync(() =>
          integrateWorkerAttempt({
            baseCommitSha,
            missionBranch: context.missionBranch,
            missionWorktreePath: context.missionWorktreePath,
            workerBranch: attempt.branch,
            workerWorktreePath: attempt.worktreePath,
          })
        )
      );
      store.clearAttemptIntegrationStarted(attempt.id);

      if (!integrated.ok) {
        return yield* handleIntegrationFailure({
          attempt,
          changedFiles: integrated.changedFiles,
          context,
          conflictPaths: integrated.conflictPaths,
          detail: integrated.message,
          diffStatText: integrated.diffStatText,
          run,
          task,
          workerCommitSha: integrated.commitSha,
        });
      }

      clearWatchdogAttempt(attempt.workerWorkspaceId);
      const completed = completeTaskOrConflict({
        attemptId: attempt.id,
        changedFiles: integrated.changedFiles,
        commitSha: integrated.mergeCommitSha,
        diffStatText: integrated.diffStatText,
        outputJson:
          input.outputJson === undefined
            ? null
            : JSON.stringify(input.outputJson),
        summary: input.summary,
        taskId: task.id,
      });
      if (completed === null) {
        const current = latestAttemptForTask(task.id);
        const status =
          current !== null && current.id === attempt.id
            ? current.status
            : "settled";
        return yield* missionError(
          "invalid_input",
          `attempt ${attempt.id} already settled (status: ${status})`
        );
      }
      const finalized = requireRun(run.id).status === "completed";
      const trace = {
        missionWorkspaceId: run.missionWorkspaceId,
        runId: run.id,
        taskId: task.id,
        attemptId: attempt.id,
      };
      logFor("dag-scheduler").info({
        event: "task.completion_committed",
        ...trace,
        finalized,
      });
      if (finalized) {
        logFor("dag-scheduler").info({ event: "review.pending", ...trace });
      }
      yield* finalized
        ? drainReviewHandoffs()
        : scheduleReadyTasks(run.id).pipe(
            logSchedulerError("schedule", run.id)
          );
      yield* callbacks
        .broadcastOrchestration(run.missionWorkspaceId)
        .pipe(logSchedulerError("snapshot.broadcast", run.id));
      dropWorkerWorktree(context, attempt);
      setWorkerWorkspaceStatus(attempt.workerWorkspaceId, "done");
      const releaseStarted = Date.now();
      logFor("dag-scheduler").info({
        event: "worker.release_started",
        ...trace,
      });
      yield* callbacks.releaseWorkerWorkspace(attempt.workerWorkspaceId).pipe(
        Effect.tap(() =>
          Effect.sync(() =>
            logFor("dag-scheduler").info({
              event: "worker.release_finished",
              ...trace,
              durationMs: Date.now() - releaseStarted,
            })
          )
        ),
        logSchedulerError("worker.release", run.id)
      );

      if (finalized) {
        return {
          detail: "every task merged; Adversarial Review handoff recorded",
          taskId: task.id,
          taskStatus: completed.task.status,
        };
      }

      const promoted = completed.promotedTaskIds.length;
      return {
        detail:
          promoted === 0
            ? "merged into the Mission branch"
            : `merged into the Mission branch and promoted ${promoted} downstream task(s)`,
        taskId: task.id,
        taskStatus: completed.task.status,
      };
    });

  /**
   * Turn-stop heuristic: a worker turn that ends while its attempt is still
   * `starting`/`running` never called `complete_task` or `message_leader`, so it
   * counts as a failed attempt. Once `maxRetries` is reached the circuit breaker
   * trips and the Leader is woken with the failure context.
   */
  const handleWorkerTurnEndedWithoutCompletion = (
    workerWorkspaceId: string,
    errorText?: string
  ): Effect.Effect<void> =>
    Effect.gen(function* handleWorkerTurnEndedWithoutCompletion() {
      if (!workerWorkspaces.has(workerWorkspaceId)) {
        return;
      }
      const attempt = activeAttemptForWorker(workerWorkspaceId);
      if (attempt === null) {
        return;
      }
      const task = requireTask(attempt.taskId);
      const run = requireRun(task.runId);
      const outcome = settleAttemptFailureOrConflict(
        {
          attemptId: attempt.id,
          failedStage: "execution",
          lastError:
            errorText ??
            "worker turn ended without complete_task or message_leader",
        },
        { stage: "worker.turn_ended", taskId: task.id }
      );
      clearWatchdogAttempt(workerWorkspaceId);
      yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
      if (outcome === null) {
        // Another path — a completion, the reaper, a cancel — settled this
        // attempt first; there is nothing left to settle or escalate.
        return;
      }

      if (outcome.circuitBroken) {
        yield* escalateToLeader({
          detail:
            outcome.attempt.lastError ?? "worker turn ended without reporting",
          failedStage: "execution",
          run,
          task: outcome.task,
        });
        settleRunAfterTerminalPass(run.id);
        return;
      }

      const context = yield* callbacks.missionContext(run.missionWorkspaceId);
      if (context !== null) {
        dropWorkerWorktree(context, attempt);
      }
      yield* callbacks.releaseWorkerWorkspace(workerWorkspaceId);
      yield* scheduleReadyTasks(run.id).pipe(
        logSchedulerError("schedule", run.id)
      );
      settleRunAfterTerminalPass(run.id);
    });

  /**
   * `message_leader`: `progress` is recorded only; `question`/`stuck` park the
   * attempt (freeing its concurrency slot), record the message, wake the Leader,
   * and immediately start any other ready task.
   */
  const handleMessageLeader = (input: {
    readonly workerWorkspaceId: string;
    readonly kind: "question" | "stuck" | "progress";
    readonly message: string;
  }): Effect.Effect<DagSchedulerResult, MissionError> =>
    Effect.gen(function* handleMessageLeader() {
      const attempt = latestAttemptForWorker(input.workerWorkspaceId);
      if (attempt === null) {
        return yield* missionError(
          "invalid_input",
          `no orchestration attempt for ${input.workerWorkspaceId}`
        );
      }
      const task = requireTask(attempt.taskId);
      const run = requireRun(task.runId);

      if (input.kind === "progress") {
        store.recordMessage({
          attemptId: attempt.id,
          body: input.message,
          generation: run.consumerGeneration,
          kind: "progress",
          runId: run.id,
          sender: "worker",
          taskId: task.id,
        });
        yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
        return {
          detail: "progress recorded",
          taskId: task.id,
          taskStatus: task.status,
        };
      }

      setTaskStatus(task.id, "parked");
      db.update(orchestrationAttempts)
        .set({ status: "parked" })
        .where(eq(orchestrationAttempts.id, attempt.id))
        .run();
      store.recordMessage({
        attemptId: attempt.id,
        body: input.message,
        generation: run.consumerGeneration,
        kind: input.kind,
        runId: run.id,
        sender: "worker",
        taskId: task.id,
      });
      yield* wakeLeaderDurably({
        attemptId: attempt.id,
        prompt: buildLeaderQuestionPrompt({
          kind: input.kind,
          message: input.message,
          taskId: task.id,
          taskKey: task.key,
          taskTitle: task.title,
        }),
        run,
        task,
      });
      yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
      yield* scheduleReadyTasks(run.id).pipe(
        logSchedulerError("schedule", run.id)
      );
      return {
        detail: `parked and woke the leader (${input.kind})`,
        taskId: task.id,
        taskStatus: "parked",
      };
    });

  /**
   * `update_todos`: replaces this attempt's Work Slice checklist and broadcasts
   * the Orchestrator snapshot, so the desktop **Work Slice** card tracks the
   * worker live. Unchecked **Todos** never block `complete_task`.
   */
  const updateWorkerTodos = (input: {
    readonly workerWorkspaceId: string;
    readonly todos: readonly TaskTodoItemDto[];
  }): Effect.Effect<readonly TaskTodoItemDto[], MissionError> =>
    Effect.gen(function* updateWorkerTodos() {
      const attempt = activeAttemptForWorker(input.workerWorkspaceId);
      if (attempt === null) {
        return yield* missionError(
          "invalid_input",
          `no running orchestration attempt for ${input.workerWorkspaceId}`
        );
      }
      const task = requireTask(attempt.taskId);
      const run = requireRun(task.runId);
      const todos = store.updateTaskTodos(task.id, input.todos);
      yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
      return todos;
    });

  /**
   * `message_worker`: `reply` resumes a parked worker with the Leader's answer,
   * `steer` pushes a correction into the running turn without restarting it.
   */
  const handleMessageWorker = (input: {
    readonly missionId: string;
    readonly taskId: string;
    readonly message: string;
    readonly mode?: "reply" | "steer" | undefined;
  }): Effect.Effect<DagSchedulerResult, MissionError> =>
    Effect.gen(function* handleMessageWorker() {
      const task = resolveTask(input.missionId, input.taskId);
      if (task === null) {
        return yield* missionError(
          "invalid_phase",
          `no orchestration task "${input.taskId}" in this Mission`
        );
      }
      const run = requireRun(task.runId);
      const attempt = latestAttemptForTask(task.id);
      if (attempt === null) {
        return yield* missionError(
          "invalid_phase",
          `task "${task.key}" has no worker attempt to message`
        );
      }
      const parked = task.status === "parked" || attempt.status === "parked";
      const mode = input.mode ?? "reply";

      if (parked) {
        store.recordMessage({
          attemptId: attempt.id,
          body: input.message,
          generation: run.consumerGeneration,
          kind: "reply",
          runId: run.id,
          sender: "leader",
          taskId: task.id,
        });
        workerWorkspaces.add(attempt.workerWorkspaceId);
        // The reply is only a resume once its turn exists. Registered like a
        // fresh launch, so a queued prompt marks the attempt when it drains
        // instead of the row claiming a live worker straight away.
        dispatchAttempts.set(attempt.workerWorkspaceId, attempt.id);
        const delivery = yield* callbacks.startWorkerTurn(
          attempt.workerWorkspaceId,
          `# Leader reply for task \`${task.key}\`\n\n${input.message.trim()}\n\nContinue this task inside \`${attempt.worktreePath}\` and finish with \`complete_task({ summary, outputJson })\`.`,
          run.missionWorkspaceId
        );
        if (delivery === "queued") {
          // Nothing changed yet: the worker is still parked until the turn it
          // is queued behind ends. The registration stays — the hub's
          // `markWorkerDispatched` fires when the drained prompt's turn is
          // created, and that is what moves attempt and task to `running`.
          yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
          return {
            detail:
              "reply queued behind a live turn; the worker stays parked until it drains",
            taskId: task.id,
            taskStatus: task.status,
          };
        }
        markWorkerDispatched(attempt.workerWorkspaceId);
        yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
        return {
          detail: "reply delivered; worker resumed",
          taskId: task.id,
          taskStatus: requireTask(task.id).status,
        };
      }

      if (mode === "steer" || attempt.status === "running") {
        // A steer grants the attempt a fresh struggle budget, then the steer is
        // pushed straight into the live turn instead of queueing behind it.
        watchdog.resetOnSteer(attempt.id);
        logFor("dag-scheduler").info({
          event: "worker.steer",
          attemptId: attempt.id,
          taskId: task.id,
          workerWorkspaceId: attempt.workerWorkspaceId,
        });
        store.recordMessage({
          attemptId: attempt.id,
          body: input.message,
          generation: run.consumerGeneration,
          kind: "steer",
          runId: run.id,
          sender: "leader",
          taskId: task.id,
        });
        yield* callbacks.steerWorkerTurn(
          attempt.workerWorkspaceId,
          input.message
        );
        yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
        return {
          detail: "steer delivered",
          taskId: task.id,
          taskStatus: task.status,
        };
      }

      return yield* missionError(
        "invalid_phase",
        `task "${task.key}" is ${task.status}; only a parked worker accepts a reply`
      );
    });

  /** Keys of this task's upstream tasks that have not completed yet. */
  const unmetDependencyKeys = (taskId: string): string[] =>
    db
      .select({ key: orchestrationTasks.key })
      .from(orchestrationTaskEdges)
      .innerJoin(
        orchestrationTasks,
        eq(orchestrationTaskEdges.fromTaskId, orchestrationTasks.id)
      )
      .where(
        and(
          eq(orchestrationTaskEdges.toTaskId, taskId),
          ne(orchestrationTasks.status, "completed")
        )
      )
      .all()
      .map((row) => row.key);

  /**
   * A user cancelled this worker turn. The turn-stop heuristic would read that
   * as a worker that never reported, charge a failure, and eventually trip the
   * breaker over a decision the human made — so this settles the attempt
   * `cancelled` instead, without a failure credit, and reschedules the slice.
   */
  const handleUserCancelledWorkerTurn = (
    workerWorkspaceId: string
  ): Effect.Effect<void> =>
    Effect.gen(function* handleUserCancelledWorkerTurn() {
      const attempt = activeAttemptForWorker(workerWorkspaceId);
      if (attempt === null) {
        return;
      }
      const task = requireTask(attempt.taskId);
      const run = requireRun(task.runId);
      const outcome = store.settleAttemptCancelled({
        attemptId: attempt.id,
        lastError: "cancelled by user",
      });
      dispatchAttempts.delete(workerWorkspaceId);
      clearWatchdogAttempt(workerWorkspaceId);
      logFor("dag-scheduler").info({
        event: "worker.user_cancelled",
        attemptId: attempt.id,
        alreadySettled: outcome.alreadySettled === true,
        taskId: task.id,
      });
      yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
      const context = yield* callbacks.missionContext(run.missionWorkspaceId);
      if (context !== null) {
        dropWorkerWorktree(context, attempt);
      }
      yield* callbacks.releaseWorkerWorkspace(workerWorkspaceId);
      yield* scheduleReadyTasks(run.id).pipe(
        logSchedulerError("schedule", run.id)
      );
    });

  /**
   * Consequences of a reap: the reap itself settles the attempt, and this turns
   * the settlement into what the operator needs — the harness stopped, the
   * workspace released, a durable note in the run history, a re-projected DAG,
   * a fresh scheduling pass, and a Leader wake when the task is now wedged.
   *
   * The worktree is left to the orphaned-worktree sweeper: the attempt is
   * settled, so the sweeper removes it on its next pass.
   */
  const handleReapedAttempts = (
    reaped: readonly ReapedAttempt[]
  ): Effect.Effect<void> =>
    Effect.gen(function* reapConsequences() {
      const touchedRuns = new Map<string, OrchestrationRunRow>();
      for (const entry of reaped) {
        dispatchAttempts.delete(entry.workerWorkspaceId);
        clearWatchdogAttempt(entry.workerWorkspaceId);
        // The harness may already be gone; a failed stop is not a reason to
        // skip the release or the record.
        yield* callbacks
          .cancelWorkerTurn(entry.workerWorkspaceId)
          .pipe(logSchedulerError("reap.cancel_turn", entry.attemptId));
        yield* callbacks
          .releaseWorkerWorkspace(entry.workerWorkspaceId)
          .pipe(logSchedulerError("reap.release_workspace", entry.attemptId));
        const task = db
          .select()
          .from(orchestrationTasks)
          .where(eq(orchestrationTasks.id, entry.taskId))
          .get();
        if (task === undefined) {
          continue;
        }
        const run = db
          .select()
          .from(orchestrationRuns)
          .where(eq(orchestrationRuns.id, task.runId))
          .get();
        if (run === undefined) {
          continue;
        }
        touchedRuns.set(run.id, run);
        store.recordMessage({
          attemptId: entry.attemptId,
          body: `attempt #${entry.attemptNumber} reaped: no worker activity for ${Math.round(entry.idleMs / 1000)}s`,
          generation: run.consumerGeneration,
          kind: "progress",
          metadataJson: JSON.stringify({ reaped: true }),
          runId: run.id,
          sender: "watchdog",
          taskId: task.id,
        });
      }
      for (const run of touchedRuns.values()) {
        yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
        if (!SCHEDULABLE_RUN_STATUSES.includes(run.status)) {
          continue;
        }
        yield* scheduleReadyTasks(run.id).pipe(
          logSchedulerError("schedule", run.id)
        );
        // Only after the pass: a task the reap freed may already have a fresh
        // worker, and waking the Leader about it would be a false alarm.
        for (const entry of reaped) {
          const task = db
            .select()
            .from(orchestrationTasks)
            .where(eq(orchestrationTasks.id, entry.taskId))
            .get();
          if (
            task === undefined ||
            task.runId !== run.id ||
            task.status !== "ready"
          ) {
            continue;
          }
          if (store.liveAttemptForTask(task.id) !== null) {
            continue;
          }
          yield* wakeLeaderDurably({
            attemptId: entry.attemptId,
            prompt: buildReapedAttemptPrompt({
              attemptNumber: entry.attemptNumber,
              idleSeconds: Math.round(entry.idleMs / 1000),
              taskKey: task.key,
              taskTitle: task.title,
            }),
            run,
            task,
          });
        }
        settleRunAfterTerminalPass(run.id);
      }
    });

  /** `manage_task`: cancel (cascading), retry, or split one orchestration task. */
  const handleManageTask = (input: {
    readonly missionId: string;
    readonly taskId: string;
    readonly action: "cancel" | "retry" | "split";
    readonly reason?: string | undefined;
    readonly subtasks?: readonly TaskSpecInput[] | undefined;
  }): Effect.Effect<DagSchedulerResult, MissionError> =>
    Effect.gen(function* handleManageTask() {
      const task = resolveTask(input.missionId, input.taskId);
      if (task === null) {
        return yield* missionError(
          "invalid_input",
          `no orchestration task "${input.taskId}" in this Mission`
        );
      }
      const run = requireRun(task.runId);
      if (run.status === "interrupted" && input.action !== "cancel") {
        return yield* missionError("invalid_input", INTERRUPTED_RUN_REFUSAL);
      }

      if (input.action === "retry") {
        const retried = retryTask(task);
        if ("reason" in retried) {
          if (retried.reason === "live_worker") {
            return yield* missionError(
              "invalid_input",
              retryRefusalMessage(task, retried.live)
            );
          }
          // A blocked task is refused by status too, and the refusal still has
          // to name what it waits on: otherwise the Leader retries the same
          // blocked task instead of the failed upstream one.
          const waiting = unmetDependencyKeys(task.id);
          return yield* missionError(
            "invalid_input",
            `task "${task.key}" is "${task.status}", so there is nothing to reset; retry only works on \`failed\` tasks${
              waiting.length === 0
                ? ""
                : ` — this one cannot start until these complete: ${waiting.join(", ")}`
            }`
          );
        }
        // The run-status repair may have marked this run failed; a retry
        // re-arms work, so the run is driven again and the fresh claim is not
        // refused as unschedulable.
        if (run.status === "failed") {
          setRunStatus(run.id, "running");
        }
        yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
        yield* scheduleReadyTasks(run.id).pipe(
          logSchedulerError("schedule", run.id)
        );
        // A retried task whose upstream work is unfinished will sit in `ready`
        // until those complete; naming them is what stops the Leader from
        // retrying the same task again on the next turn (review M7).
        const waiting = unmetDependencyKeys(task.id);
        return {
          detail:
            waiting.length === 0
              ? "task reset to ready"
              : `task reset to ready, but it cannot start until these complete: ${waiting.join(", ")}`,
          taskId: task.id,
          taskStatus: "ready",
        };
      }

      const context = yield* callbacks.missionContext(run.missionWorkspaceId);

      if (input.action === "cancel") {
        const cancelled = cancelTaskTree({ context, run, task });
        for (const workerWorkspaceId of cancelled.workerWorkspaceIds) {
          yield* callbacks.cancelWorkerTurn(workerWorkspaceId);
        }
        yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
        return {
          detail: `${input.reason?.trim() ?? "cancelled by leader"} (${cancelled.taskIds.length} task(s) cancelled)`,
          taskId: task.id,
          taskStatus: "cancelled",
        };
      }

      const subtasks = input.subtasks ?? [];
      if (subtasks.length === 0) {
        return yield* missionError(
          "invalid_input",
          'manage_task action "split" requires subtasks'
        );
      }
      const graph = validateDagSpec(subtasks, []);
      if (!graph.ok) {
        return yield* missionError("invalid_input", graph.message);
      }
      const duplicates = graph.tasks.filter((subtask) =>
        taskKeyExists(run.id, subtask.key)
      );
      if (duplicates.length > 0) {
        return yield* missionError(
          "invalid_input",
          `subtask key(s) already used in this run: ${duplicates.map((dup) => dup.key).join(", ")}`
        );
      }
      const inserted = splitTask({ context, run, subtasks: graph.tasks, task });
      for (const workerWorkspaceId of inserted.workerWorkspaceIds) {
        yield* callbacks.cancelWorkerTurn(workerWorkspaceId);
      }
      if (run.status === "failed") {
        // Split re-arms work on a failed run: drive it again.
        setRunStatus(run.id, "running");
      }
      yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
      yield* scheduleReadyTasks(run.id).pipe(
        logSchedulerError("schedule", run.id)
      );
      return {
        detail: `replaced with ${inserted.taskIds.length} subtask(s)`,
        taskId: task.id,
        taskStatus: "cancelled",
      };
    });

  /**
   * Resolves an attempt that died inside its merge against git.
   *
   * `integrateWorkerAttempt` merges into the Mission branch and only then writes
   * the settlement, so a crash between the two leaves a merged branch with a
   * `running` attempt. Git is the source of truth: an ancestor worker branch
   * means the merge landed, so the attempt and the task complete instead of
   * failing and re-running work that is already in.
   *
   * Returns false when the merge did not land, leaving the caller to fail it.
   */
  const reconcileInterruptedIntegration = (input: {
    readonly attempt: OrchestrationAttemptRow;
    readonly run: OrchestrationRunRow;
    readonly runtimeEpoch: string;
  }): Effect.Effect<boolean> =>
    Effect.gen(function* reconcileMergedAttempt() {
      const context = yield* callbacks.missionContext(
        input.run.missionWorkspaceId
      );
      if (context === null) {
        return false;
      }
      // "Ancestor" alone is not evidence: a branch cut from the Mission branch
      // and never committed to is trivially an ancestor, and completing its
      // task would record a slice that produced nothing. The merge landed only
      // when the worker branch advanced past the run's base *and* that tip is
      // reachable from the Mission branch.
      const workerHead = revParse(context.projectRoot, input.attempt.branch);
      if (workerHead === null) {
        return false;
      }
      if (
        input.run.baseCommitSha !== null &&
        workerHead === input.run.baseCommitSha
      ) {
        return false;
      }
      const ancestor = runGit(context.projectRoot, [
        "merge-base",
        "--is-ancestor",
        input.attempt.branch,
        context.missionBranch,
      ]);
      if (!ancestor.ok) {
        return false;
      }
      const summary = "integration recovered: branch already merged at boot";
      const completed = completeTaskOrConflict({
        attemptId: input.attempt.id,
        summary,
        taskId: input.attempt.taskId,
      });
      if (completed === null) {
        return true;
      }
      store.recordMessage({
        attemptId: input.attempt.id,
        body: `attempt #${input.attempt.attemptNumber} ${summary}; the Mission branch already carries ${input.attempt.branch}`,
        generation: input.run.consumerGeneration,
        kind: "progress",
        metadataJson: JSON.stringify({ integrationRecovered: true }),
        runId: input.run.id,
        sender: "watchdog",
        taskId: completed.task.id,
      });
      logFor("dag-scheduler").info({
        event: "startup.integration_recovered",
        attemptId: input.attempt.id,
        missionWorkspaceId: input.run.missionWorkspaceId,
        runtimeEpoch: input.runtimeEpoch,
        taskKey: completed.task.key,
      });
      db.update(orchestrationAttempts)
        .set({ liveness: "unverifiable" })
        .where(eq(orchestrationAttempts.id, input.attempt.id))
        .run();
      return true;
    });

  /**
   * Boot reconciliation: a restart killed every live harness process, so each
   * surviving attempt is re-recorded as an `unverifiable` execution failure, its
   * snapshot is re-emitted, and any newly `ready` task is scheduled again.
   */
  const recoverActiveRunsOnStartup = (
    runtimeEpoch: string = newRuntimeEpoch()
  ): Effect.Effect<void> =>
    Effect.gen(function* recoverActiveRunsOnStartup() {
      /**
       * Fences this boot: any attempt stamped with another epoch was started by
       * a process that no longer exists, so its harness cannot be alive.
       * Stamping first means the fence holds even if a launch races this pass,
       * and it is what makes "started by a previous process" checkable instead
       * of assumed.
       */
      store.stampRuntimeEpoch(runtimeEpoch);
      store.repairCompletedRuns(true);
      store.parkPendingReviews();
      const runs = db
        .select()
        .from(orchestrationRuns)
        .where(
          inArray(orchestrationRuns.status, [
            ...SCHEDULABLE_RUN_STATUSES,
            // A run the status repair closed as `failed` still owes its
            // undelivered Leader briefs: the redrive below is the only thing
            // that replays them after a crash.
            "failed",
          ])
        )
        .all();

      for (const run of runs) {
        const taskIds = db
          .select({ id: orchestrationTasks.id })
          .from(orchestrationTasks)
          .where(eq(orchestrationTasks.runId, run.id))
          .all()
          .map((row) => row.id);
        if (taskIds.length === 0) {
          continue;
        }
        // `parked` joins the live slots: a parked worker's harness cannot
        // survive a restart either, so its task must be re-armed for a retry.
        const liveAttempts = db
          .select()
          .from(orchestrationAttempts)
          .where(
            and(
              inArray(orchestrationAttempts.taskId, taskIds),
              inArray(orchestrationAttempts.status, [
                ...SLOT_HOLDING_ATTEMPT_STATUSES,
                "parked",
              ])
            )
          )
          .all();
        let interruptedAny = false;
        for (const attempt of liveAttempts) {
          workerWorkspaces.add(attempt.workerWorkspaceId);
          if (attempt.runtimeEpoch === runtimeEpoch) {
            // Started by *this* process: its liveness is unverifiable but ours.
            // Killing it would abort work that is still running, so the fence
            // reports the ambiguity instead of settling it.
            db.update(orchestrationAttempts)
              .set({ liveness: "unverifiable" })
              .where(eq(orchestrationAttempts.id, attempt.id))
              .run();
            logFor("dag-scheduler").info({
              event: "startup.live_attempt.kept",
              attemptId: attempt.id,
              missionWorkspaceId: run.missionWorkspaceId,
            });
            continue;
          }
          if (attempt.status === "parked") {
            // The question is still open. Preserve the parked attempt and its
            // worktree; Resume All re-briefs the question instead of sending a
            // continuation prompt across it.
            store.markAttemptInterrupted(
              attempt.id,
              "parked: server restarted while this worker awaited a reply"
            );
            interruptedAny = true;
            const task = store
              .getRunSnapshot(run.id)
              ?.tasks.find((row) => row.id === attempt.taskId);
            if (task === undefined) {
              throw new Error(
                `orchestration task not found: ${attempt.taskId}`
              );
            }
            store.recordMessage({
              attemptId: attempt.id,
              body: `task \`${task.key}\` interrupted: the app restarted while this worker awaited a reply — press Resume All to continue it in place`,
              generation: run.consumerGeneration,
              kind: "progress",
              runId: run.id,
              sender: "leader",
              taskId: task.id,
            });
            logFor("dag-scheduler").info({
              event: "startup.task_interrupted",
              attemptId: attempt.id,
              missionWorkspaceId: run.missionWorkspaceId,
              taskKey: task.key,
            });
            continue;
          }
          // A merge is the one step that leaves SQLite before it settles, so an
          // attempt killed inside it is resolved against git: when the worker
          // branch is already an ancestor of the Mission branch the merge
          // landed, and re-running the slice would duplicate work.
          if (attempt.integrationStartedAt !== null) {
            const reconciled = yield* reconcileInterruptedIntegration({
              attempt,
              run,
              runtimeEpoch,
            });
            if (reconciled) {
              store.parkPendingReviews(run.id);
              continue;
            }
          }
          store.markAttemptInterrupted(
            attempt.id,
            attempt.integrationStartedAt === null
              ? "server restarted while this worker was running"
              : "interrupted mid-integration"
          );
          interruptedAny = true;
          const task = store
            .getRunSnapshot(run.id)
            ?.tasks.find((row) => row.id === attempt.taskId);
          if (task === undefined) {
            throw new Error(`orchestration task not found: ${attempt.taskId}`);
          }
          store.recordMessage({
            attemptId: attempt.id,
            body: `task \`${task.key}\` interrupted: the app restarted mid-work — press Resume All to continue it in place`,
            generation: run.consumerGeneration,
            kind: "progress",
            runId: run.id,
            sender: "leader",
            taskId: task.id,
          });
          logFor("dag-scheduler").info({
            event: "startup.task_interrupted",
            attemptId: attempt.id,
            missionWorkspaceId: run.missionWorkspaceId,
            taskKey: task.key,
          });
        }
        if (interruptedAny && run.status !== "failed") {
          store.markRunInterrupted(run.id);
          logFor("dag-scheduler").info({
            event: "startup.run_interrupted",
            missionWorkspaceId: run.missionWorkspaceId,
            runId: run.id,
          });
        }
        // Re-register surviving worker workspaces so `endTurn` still detects
        // a worker turn that settles without completing its task.
        for (const attempt of db
          .select()
          .from(orchestrationAttempts)
          .where(inArray(orchestrationAttempts.taskId, taskIds))
          .orderBy(desc(orchestrationAttempts.startedAt))
          .limit(32)
          .all()) {
          workerWorkspaces.add(attempt.workerWorkspaceId);
        }
        yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
        const recoveredRun = db
          .select()
          .from(orchestrationRuns)
          .where(eq(orchestrationRuns.id, run.id))
          .get();
        if (
          recoveredRun?.status === "interrupted" ||
          recoveredRun?.status === "completed"
        ) {
          continue;
        }
        // Briefs the previous process never delivered: replay them, bounded, so
        // a crash cannot silently swallow the Leader's escalation (review M6).
        // A wake that fails again stays pending for the next boot.
        for (const wake of store.listPendingWakes(run.id)) {
          logFor("dag-scheduler").info({
            event: "startup.wake_redriven",
            missionWorkspaceId: run.missionWorkspaceId,
            wakeId: wake.id,
          });
          yield* callbacks
            .wakeLeader(run.missionWorkspaceId, wake.body, { wakeId: wake.id })
            .pipe(
              Effect.catchCause((cause) =>
                Effect.sync(() => {
                  logFor("dag-scheduler").info({
                    event: "startup.wake_redrive_failed",
                    cause: String(cause),
                    wakeId: wake.id,
                  });
                })
              )
            );
        }
        // No auto-scheduling here: a restart parks the run for the human.
        settleRunAfterTerminalPass(run.id);
      }
      yield* drainReviewHandoffs();
    });

  /**
   * Fast half of a launch: resolve the Mission's git facts, name the attempt's
   * workspace/branch/worktree, then let `store.claimTaskForLaunch` fence the
   * run status, capacity, the live-attempt guard and the `ready -> running`
   * transition in one transaction. A refusal returns null — never a launch.
   */
  const claimLaunch = (
    run: OrchestrationRunRow,
    task: OrchestrationTaskRow
  ): Effect.Effect<ClaimOutcome> =>
    Effect.gen(function* claimAttempt() {
      // Recovery settles the attempts its own crash left behind; a claim that
      // lands inside it must wait rather than race those settlements.
      yield* awaitRecoveryGate();
      const context = yield* callbacks.missionContext(run.missionWorkspaceId);
      if (context === null) {
        logFor("dag-scheduler").info({
          event: "launch.refused",
          reason: "unknown_mission",
          taskId: task.id,
        });
        return { refused: "unknown_mission" };
      }
      // The claim mints the authoritative attempt number; naming needs one up
      // front, so a (rare) drift is logged and otherwise harmless.
      const plannedAttempt = nextAttemptNumber(task.id);
      const workerWorkspaceId = workerWorkspaceIdFor(
        run.missionWorkspaceId,
        task.key,
        plannedAttempt
      );
      const plan = planWorkerWorktree({
        attemptNumber: plannedAttempt,
        projectRoot: context.projectRoot,
        taskKey: task.key,
      });
      // The attempt row carries a foreign key onto its worker workspace, so the
      // row exists before the claim commits; a refused claim archives it again.
      workerWorkspaces.add(workerWorkspaceId);
      createWorkerWorkspace({
        branch: plan.branch,
        context,
        harnessId: task.harnessId,
        status: "in_progress",
        task,
        workerWorkspaceId,
        worktreePath: plan.worktreePath,
      });
      const claim = store.claimTaskForLaunch({
        branch: plan.branch,
        runId: run.id,
        taskId: task.id,
        workerWorkspaceId,
        worktreePath: plan.worktreePath,
      });
      if ("refused" in claim) {
        logFor("dag-scheduler").info({
          event: "launch.refused",
          reason: claim.refused,
          taskId: task.id,
          taskKey: task.key,
        });
        // The attempt row never existed, so nothing references this workspace:
        // delete it instead of leaving an archived ghost per refused pass.
        workerWorkspaces.delete(workerWorkspaceId);
        db.delete(workspaces).where(eq(workspaces.id, workerWorkspaceId)).run();
        return { refused: claim.refused };
      }
      if (claim.attempt.attemptNumber !== plannedAttempt) {
        logFor("dag-scheduler").info({
          event: "launch.naming.drift",
          claimed: claim.attempt.attemptNumber,
          planned: plannedAttempt,
          taskId: task.id,
        });
      }
      dispatchAttempts.set(workerWorkspaceId, claim.attempt.id);
      store.recordMessage({
        attemptId: claim.attempt.id,
        body: `claimed attempt ${claim.attempt.attemptNumber} on ${plan.branch}`,
        generation: run.consumerGeneration,
        kind: "progress",
        runId: run.id,
        sender: "leader",
        taskId: task.id,
      });
      return {
        claimed: {
          attempt: claim.attempt,
          branch: plan.branch,
          context,
          run,
          task,
          workerWorkspaceId,
          worktreePath: plan.worktreePath,
        },
      };
    });

  /**
   * Settles a claimed attempt whose preparation died: its worktree could not be
   * created, or its first turn could not start. The store's settlement is
   * compare-and-set guarded, so a second caller (a raced turn-end, the reaper)
   * finds the attempt already terminal and this becomes a logged no-op.
   */
  const settleFailedAttempt = (input: {
    readonly attemptId: string;
    readonly failedStage: OrchestrationFailedStage;
    readonly lastError: string;
    readonly run: OrchestrationRunRow;
    readonly task: OrchestrationTaskRow;
    readonly workerWorkspaceId: string;
  }): Effect.Effect<void> =>
    Effect.gen(function* settleFailed() {
      dispatchAttempts.delete(input.workerWorkspaceId);
      clearWatchdogAttempt(input.workerWorkspaceId);
      const outcome = settleAttemptFailureOrConflict(
        {
          attemptId: input.attemptId,
          failedStage: input.failedStage,
          lastError: input.lastError,
        },
        { stage: "launch.prepare", taskId: input.task.id }
      );
      if (outcome === null) {
        yield* callbacks.broadcastOrchestration(input.run.missionWorkspaceId);
        return;
      }
      logFor("dag-scheduler").info({
        event: "launch.settle.failed",
        attemptId: input.attemptId,
        failedStage: input.failedStage,
        lastError: input.lastError,
        taskId: input.task.id,
      });
      yield* callbacks.broadcastOrchestration(input.run.missionWorkspaceId);
      if (outcome.circuitBroken) {
        yield* escalateToLeader({
          detail: input.lastError,
          failedStage: input.failedStage,
          run: input.run,
          task: outcome.task,
        });
      }
      settleRunAfterTerminalPass(input.run.id);
    });

  /** Forks a claimed attempt's preparation off the scheduling pass. */
  const forkPrepare = (claimed: ClaimedLaunch): Effect.Effect<void> => {
    if (prepareScope === undefined) {
      logFor("dag-scheduler").info({
        event: "launch.prepare.inline",
        reason: "no prepareScope: this launch blocks the scheduling pass",
        taskId: claimed.task.id,
      });
      return prepareAndStart(claimed);
    }
    return prepareAndStart(claimed).pipe(
      Effect.forkIn(prepareScope),
      Effect.asVoid
    );
  };

  /**
   * Slow half of a launch: create the claimed worktree, seed its `codedb`
   * index, run the project's setup, then dispatch the first turn. A failure
   * anywhere settles the claimed attempt instead of disappearing.
   */
  const prepareAndStart = (claimed: ClaimedLaunch): Effect.Effect<void> =>
    Effect.gen(function* prepare() {
      const { attempt, context, run, task } = claimed;
      // The `starting` window contains three slow steps (git worktree, codedb
      // seed, dependency install), so the preparation fiber heartbeats before
      // each one: the reaper then measures silence, not a legitimately busy
      // install, and its deadline can be derived from the steps.
      store.touchAttemptHeartbeat(attempt.id);
      const created = createWorkerWorktree({
        branch: claimed.branch,
        missionBranch: context.missionBranch,
        projectRoot: context.projectRoot,
        worktreePath: claimed.worktreePath,
      });
      if (!created.ok) {
        yield* settleFailedAttempt({
          attemptId: attempt.id,
          failedStage: "worktree_create",
          lastError: created.message,
          run,
          task,
          workerWorkspaceId: claimed.workerWorkspaceId,
        });
        return;
      }
      // Seed this slice's `codedb` index from the Mission's before its first
      // turn: parallel Workers then inherit the whole repo index (and the
      // frozen contracts) instead of each cold-scanning the tree. Single-flight
      // per Mission, best-effort, never fails the spawn.
      store.touchAttemptHeartbeat(attempt.id);
      yield* Effect.promise(() =>
        seedCodedbIndex(context.missionWorktreePath, claimed.worktreePath)
      );
      // The fresh Worker worktree runs the project's own setup (e.g. `bun
      // install`) before its turn starts, so no worker burns its first
      // attempt on missing dependencies. Best-effort: a failed setup never
      // blocks the spawn, it only surfaces as a progress message.
      //
      // Detection runs here, not inside the callback, so the "running" line
      // can name the command while the install is still going: a worktree
      // with nothing to install stays silent.
      store.touchAttemptHeartbeat(attempt.id);
      const detectedSetup = detectSetupCommand(claimed.worktreePath);
      if (detectedSetup !== null) {
        store.recordMessage({
          attemptId: attempt.id,
          body: `worktree setup: ${detectedSetup.command} (running)`,
          generation: run.consumerGeneration,
          kind: "progress",
          runId: run.id,
          sender: "leader",
          taskId: task.id,
        });
      }
      const setup = yield* callbacks.setupWorktree(claimed.worktreePath);
      if (setup.ran) {
        store.recordMessage({
          attemptId: attempt.id,
          body: setup.ok
            ? `worktree setup finished (${setup.command})`
            : `worktree setup failed (${setup.command}): ${setup.tail.join(" | ")}`,
          generation: run.consumerGeneration,
          kind: "progress",
          runId: run.id,
          sender: "leader",
          taskId: task.id,
        });
      }
      const delivery = yield* callbacks.startWorkerTurn(
        claimed.workerWorkspaceId,
        buildWorkerPrompt({
          attemptNumber: attempt.attemptNumber,
          missionBranch: context.missionBranch,
          missionId: run.missionWorkspaceId,
          outputSchemaJson: task.outputSchemaJson,
          ownedPaths: parseStringArray(task.ownedPathsJson),
          taskDescription: task.description,
          taskKey: task.key,
          taskTitle: task.title,
          upstream: upstreamPointers(task),
          worktreePath: claimed.worktreePath,
          contractFiles: contractFilesOf(run),
          contractSummary: run.contractSummary,
          specFiles: specFilePaths(context, run.missionWorkspaceId),
          todos: todosOfTask(task),
        }),
        run.missionWorkspaceId
      );
      // Registered only once the turn is live: the watchdog's inactivity clock
      // measures a dispatching worker, and a multi-minute install is not a
      // struggling worker (review M1).
      registerWatchdogAttempt({
        attemptId: attempt.id,
        task,
        workerWorkspaceId: claimed.workerWorkspaceId,
      });
      // A queued prompt must not make the attempt read as `running`: it is
      // marked when the hub's `startTurn` delivers it (`markWorkerDispatched`).
      if (delivery === "sent") {
        markWorkerDispatched(claimed.workerWorkspaceId);
      }
      yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
    }).pipe(
      Effect.catchCause((cause) =>
        Cause.hasInterruptsOnly(cause)
          ? Effect.sync(() => {
              // A shutting-down scope interrupts preparation: the restart /
              // reaper path owns that attempt, not a failure settlement.
              logFor("dag-scheduler").info({
                event: "launch.prepare.interrupted",
                taskId: claimed.task.id,
              });
            })
          : settleFailedAttempt({
              attemptId: claimed.attempt.id,
              failedStage: "session_start",
              lastError: String(cause),
              run: claimed.run,
              task: claimed.task,
              workerWorkspaceId: claimed.workerWorkspaceId,
            })
      ),
      Effect.onExit(() =>
        Effect.sync(() => launchInFlight.delete(claimed.task.id))
      )
    );

  /**
   * `max` mode hands a conflicted slice to the final `wire` task instead of
   * re-running the worker: the worker task completes with the conflict recorded
   * on its artifact, and `wire-integrate` resolves the cross-slice merge on the
   * Mission branch with the whole picture in front of it.
   */
  const handConflictToWireTask = (input: {
    readonly attempt: OrchestrationAttemptRow;
    readonly changedFiles: readonly string[];
    readonly conflictPaths: readonly string[];
    readonly context: DagMissionContext;
    readonly diffStatText: string;
    readonly run: OrchestrationRunRow;
    readonly task: OrchestrationTaskRow;
    readonly wireTask: OrchestrationTaskRow;
    readonly workerCommitSha: string;
  }): DagSchedulerResult => {
    const conflict = {
      paths: input.conflictPaths,
      resolvedBy: input.wireTask.key,
      workerBranch: input.attempt.branch,
      workerCommitSha: input.workerCommitSha,
    };
    // The branch survives the worktree so the wire pass can inspect the
    // conflicted slice; only the checkout is dropped.
    dropWorkerWorktree(input.context, input.attempt, { keepBranch: true });
    const summary = `merge conflicted in ${input.conflictPaths.length} file(s); \`${input.wireTask.key}\` resolves it`;
    store.completeTaskAndPromote({
      attemptId: input.attempt.id,
      changedFiles: input.changedFiles,
      commitSha: input.workerCommitSha,
      diffStatText: input.diffStatText,
      outputJson: JSON.stringify({ conflict }),
      summary,
      taskId: input.task.id,
    });
    store.recordMessage({
      attemptId: input.attempt.id,
      body: `${summary}: ${input.conflictPaths.join(", ")}`,
      generation: input.run.consumerGeneration,
      kind: "progress",
      metadataJson: JSON.stringify({ conflict }),
      runId: input.run.id,
      sender: "leader",
      taskId: input.task.id,
    });
    setWorkerWorkspaceStatus(input.attempt.workerWorkspaceId, "done");
    return {
      detail: `merge conflicted; \`${input.wireTask.key}\` integrates ${input.attempt.branch} on ${input.context.missionBranch}`,
      taskId: input.task.id,
      taskStatus: "completed",
    };
  };

  /** Records an integration failure and decides repair vs. circuit break. */
  const handleIntegrationFailure = (input: {
    readonly attempt: OrchestrationAttemptRow;
    readonly changedFiles: readonly string[];
    readonly context: DagMissionContext;
    readonly conflictPaths: readonly string[];
    readonly detail: string;
    readonly diffStatText: string;
    readonly run: OrchestrationRunRow;
    readonly task: OrchestrationTaskRow;
    readonly workerCommitSha: string;
  }): Effect.Effect<DagSchedulerResult, MissionError> =>
    Effect.gen(function* handleIntegrationFailure() {
      // In `max` mode a conflicted slice is the wire task's job, not a strike.
      const wireTask =
        input.run.mode === "max" ? wireTaskForRun(input.run.id) : null;
      if (wireTask !== null && input.conflictPaths.length > 0) {
        const handedOff = handConflictToWireTask({ ...input, wireTask });
        clearWatchdogAttempt(input.attempt.workerWorkspaceId);
        yield* callbacks.releaseWorkerWorkspace(
          input.attempt.workerWorkspaceId
        );
        yield* callbacks.broadcastOrchestration(input.run.missionWorkspaceId);
        yield* scheduleReadyTasks(input.run.id).pipe(
          logSchedulerError("schedule", input.run.id)
        );
        return handedOff;
      }

      const outcome = store.recordAttemptFailure({
        attemptId: input.attempt.id,
        failedStage: "integration",
        lastError: input.detail,
      });
      clearWatchdogAttempt(input.attempt.workerWorkspaceId);
      yield* callbacks.broadcastOrchestration(input.run.missionWorkspaceId);

      if (outcome.circuitBroken) {
        dropWorkerWorktree(input.context, input.attempt);
        yield* escalateToLeader({
          detail: input.detail,
          failedStage: "integration",
          run: input.run,
          task: outcome.task,
        });
        settleRunAfterTerminalPass(input.run.id);
        return {
          detail: `merge failed; circuit broken after ${outcome.task.failureCount} attempt(s)`,
          taskId: input.task.id,
          taskStatus: outcome.task.status,
        };
      }

      if (input.conflictPaths.length > 0) {
        const repair = store.recordAttemptStart({
          attemptNumber: input.attempt.attemptNumber + 1,
          branch: input.attempt.branch,
          taskId: input.task.id,
          workerWorkspaceId: input.attempt.workerWorkspaceId,
          worktreePath: input.attempt.worktreePath,
        });
        store.recordMessage({
          attemptId: repair.id,
          body: input.detail,
          generation: input.run.consumerGeneration,
          kind: "progress",
          runId: input.run.id,
          sender: "leader",
          taskId: input.task.id,
        });
        workerWorkspaces.add(input.attempt.workerWorkspaceId);
        registerWatchdogAttempt({
          attemptId: repair.id,
          task: input.task,
          workerWorkspaceId: input.attempt.workerWorkspaceId,
        });
        // A repair is a launch and follows the same claim → dispatch discipline:
        // without this entry no delivery path can ever promote the attempt, and
        // a silent repair would be reaped while it is still merging.
        dispatchAttempts.set(input.attempt.workerWorkspaceId, repair.id);
        const delivery = yield* callbacks
          .startWorkerTurn(
            input.attempt.workerWorkspaceId,
            buildConflictRepairPrompt({
              conflictPaths: input.conflictPaths,
              missionBranch: input.context.missionBranch,
              taskKey: input.task.key,
              taskTitle: input.task.title,
              worktreePath: input.attempt.worktreePath,
            }),
            input.run.missionWorkspaceId
          )
          .pipe(
            Effect.map((value) => ({ ok: true as const, value })),
            Effect.catchCause((cause) =>
              Effect.succeed({ cause, ok: false as const })
            )
          );
        if (!delivery.ok) {
          // The repair turn never started, so the attempt would stay `starting`
          // until the reaper killed it: settle it now instead.
          dispatchAttempts.delete(input.attempt.workerWorkspaceId);
          yield* settleFailedAttempt({
            attemptId: repair.id,
            failedStage: "session_start",
            lastError: `conflict repair turn failed to start: ${String(delivery.cause)}`,
            run: input.run,
            task: input.task,
            workerWorkspaceId: input.attempt.workerWorkspaceId,
          });
          return {
            detail: `merge conflicted and the repair turn could not start: ${String(delivery.cause)}`,
            taskId: input.task.id,
            taskStatus: requireTask(input.task.id).status,
          };
        }
        if (delivery.value === "sent") {
          // "queued" stays `starting`: the queue's own dispatch marks it when
          // the prompt is actually delivered to a turn.
          markWorkerDispatched(input.attempt.workerWorkspaceId);
        }
        yield* callbacks.broadcastOrchestration(input.run.missionWorkspaceId);
        return {
          detail: `merge conflicted; repairing inside the worker worktree (attempt ${repair.attemptNumber})`,
          taskId: input.task.id,
          taskStatus: "running",
        };
      }

      dropWorkerWorktree(input.context, input.attempt);
      yield* callbacks.releaseWorkerWorkspace(input.attempt.workerWorkspaceId);
      yield* scheduleReadyTasks(input.run.id).pipe(
        logSchedulerError("schedule", input.run.id)
      );
      return {
        detail: `merge failed: ${input.detail}`,
        taskId: input.task.id,
        taskStatus: outcome.task.status,
      };
    });

  /** Wakes the Mission (Leader) session with a circuit-breaker packet. */
  const escalateToLeader = (input: {
    readonly detail: string;
    readonly failedStage: OrchestrationFailedStage;
    readonly run: OrchestrationRunRow;
    readonly task: OrchestrationTaskRow;
  }): Effect.Effect<void> =>
    Effect.gen(function* escalateToLeader() {
      yield* wakeLeaderDurably({
        attemptId: null,
        prompt: buildLeaderEscalationPrompt({
          attempts: input.task.failureCount,
          detail: input.detail,
          failedStage: input.failedStage,
          taskId: input.task.id,
          taskKey: input.task.key,
          taskTitle: input.task.title,
        }),
        run: input.run,
        task: input.task,
      });
      yield* callbacks.broadcastOrchestration(input.run.missionWorkspaceId);
    });

  /** Which tasks and live worker workspaces one cancel touched. */
  interface CancelledTasks {
    readonly taskIds: readonly string[];
    readonly workerWorkspaceIds: readonly string[];
  }

  /** Cancels a task, its live attempt, its worktree, and every downstream task. */
  const cancelTaskTree = (input: {
    readonly context: DagMissionContext | null;
    readonly run: OrchestrationRunRow;
    readonly task: OrchestrationTaskRow;
  }): CancelledTasks => {
    const targets = [
      input.task,
      ...downstreamTasks(input.run.id, input.task.id),
    ];
    const workerWorkspaceIds: string[] = [];
    for (const target of targets) {
      const attempt = cancellableAttemptForTask(target.id);
      if (attempt !== null) {
        workerWorkspaceIds.push(attempt.workerWorkspaceId);
        db.update(orchestrationAttempts)
          .set({
            endedAt: nowIso(),
            failedStage: "execution",
            lastError: "cancelled by leader",
            liveness: "exited",
            status: "cancelled",
          })
          .where(eq(orchestrationAttempts.id, attempt.id))
          .run();
        if (input.context !== null) {
          dropWorkerWorktree(input.context, attempt);
        }
        clearWatchdogAttempt(attempt.workerWorkspaceId);
        setWorkerWorkspaceStatus(attempt.workerWorkspaceId, "archived");
      }
      setTaskStatus(target.id, "cancelled");
    }
    return { taskIds: targets.map((target) => target.id), workerWorkspaceIds };
  };

  /**
   * Clears failure state so `scheduleReadyTasks` picks the task up. Discriminated
   * because the refusal reason is operator-facing: a task that still holds a
   * live worker is retryable once it settles, while a `completed` or `cancelled`
   * task is never retryable at all.
   */
  const retryTask = (task: OrchestrationTaskRow): RetryOutcome => {
    const live = store.liveAttemptForTask(task.id);
    if (live !== null) {
      return { reason: "live_worker", live };
    }
    if (!RETRYABLE_TASK_STATUSES.has(task.status)) {
      return { reason: "not_retryable" };
    }
    db.update(orchestrationTasks)
      .set({ failureCount: 0, status: "ready", updatedAt: nowIso() })
      .where(eq(orchestrationTasks.id, task.id))
      .run();
    return { ok: true };
  };

  /**
   * A saved session can be unavailable even when its worktree survived. Keep
   * that worktree and branch, but create a clean workspace/attempt so the
   * worker starts without the broken session's history.
   */
  const startFreshAttemptInPreservedWorktree = (input: {
    readonly attempt: OrchestrationAttemptRow;
    readonly context: DagMissionContext | null;
    readonly reason: string;
    readonly run: OrchestrationRunRow;
    readonly task: OrchestrationTaskRow;
  }): Effect.Effect<string> =>
    Effect.gen(function* startFreshAttempt() {
      if (input.context === null) {
        settleFailedAttempt({
          attemptId: input.attempt.id,
          failedStage: "session_start",
          lastError: input.reason,
          run: input.run,
          task: input.task,
          workerWorkspaceId: input.attempt.workerWorkspaceId,
        });
        return input.task.id;
      }
      store.settleAttemptCancelled({
        attemptId: input.attempt.id,
        lastError: input.reason,
      });
      dispatchAttempts.delete(input.attempt.workerWorkspaceId);
      setWorkerWorkspaceStatus(input.attempt.workerWorkspaceId, "archived");
      const attemptNumber = store.nextAttemptNumber(input.task.id);
      const workerWorkspaceId = workerWorkspaceIdFor(
        input.run.missionWorkspaceId,
        input.task.key,
        attemptNumber
      );
      createWorkerWorkspace({
        branch: input.attempt.branch,
        context: input.context,
        harnessId: input.task.harnessId,
        status: "in_progress",
        task: input.task,
        workerWorkspaceId,
        worktreePath: input.attempt.worktreePath,
      });
      workerWorkspaces.add(workerWorkspaceId);
      const fresh = store.recordAttemptStart({
        attemptNumber,
        branch: input.attempt.branch,
        taskId: input.task.id,
        workerWorkspaceId,
        worktreePath: input.attempt.worktreePath,
      });
      dispatchAttempts.set(workerWorkspaceId, fresh.id);
      store.recordMessage({
        attemptId: fresh.id,
        body: `fresh attempt ${attemptNumber} in the preserved worktree after resume fallback: ${input.reason}`,
        generation: input.run.consumerGeneration,
        kind: "progress",
        runId: input.run.id,
        sender: "leader",
        taskId: input.task.id,
      });
      const delivery = yield* callbacks
        .startWorkerTurn(
          workerWorkspaceId,
          buildWorkerPrompt({
            attemptNumber,
            missionBranch: input.context.missionBranch,
            missionId: input.run.missionWorkspaceId,
            outputSchemaJson: input.task.outputSchemaJson,
            ownedPaths: parseStringArray(input.task.ownedPathsJson),
            taskDescription: input.task.description,
            taskKey: input.task.key,
            taskTitle: input.task.title,
            upstream: upstreamPointers(input.task),
            worktreePath: input.attempt.worktreePath,
            contractFiles: contractFilesOf(input.run),
            contractSummary: input.run.contractSummary,
            specFiles: specFilePaths(
              input.context,
              input.run.missionWorkspaceId
            ),
            todos: todosOfTask(input.task),
          }),
          input.run.missionWorkspaceId
        )
        .pipe(
          Effect.map((value) => ({ ok: true as const, value })),
          Effect.catchCause((cause) =>
            Effect.succeed({ cause, ok: false as const })
          )
        );
      if (!delivery.ok) {
        dispatchAttempts.delete(workerWorkspaceId);
        settleFailedAttempt({
          attemptId: fresh.id,
          failedStage: "session_start",
          lastError: `fresh attempt after resume fallback failed to start: ${String(delivery.cause)}`,
          run: input.run,
          task: input.task,
          workerWorkspaceId,
        });
        return input.task.id;
      }
      registerWatchdogAttempt({
        attemptId: fresh.id,
        task: input.task,
        workerWorkspaceId,
      });
      if (delivery.value === "sent") {
        markWorkerDispatched(workerWorkspaceId);
      }
      yield* callbacks.broadcastOrchestration(input.run.missionWorkspaceId);
      return input.task.id;
    });

  /**
   * `workspace.resume` recovery for a wedged run: after a crash or the circuit
   * breaker, `failed` tasks stay failed forever and downstream tasks stay
   * `pending`, so an explicit human resume resets them and re-schedules. Live
   * attempts, parked, and completed tasks are left untouched, and one resume per
   * Mission runs at a time — two overlapping resumes would reset each other's
   * fresh tasks.
   */
  const resumeInterruptedAttempts = (
    run: OrchestrationRunRow
  ): Effect.Effect<readonly string[] | null> =>
    Effect.gen(function* resumeInterrupted() {
      const interrupted = store.listInterruptedAttempts(run.id);
      if (interrupted.length === 0) {
        return [];
      }
      const guarded = interrupted.find(
        (attempt) => attempt.revivalCount >= MAX_REVIVAL_CHAIN
      );
      if (guarded !== undefined) {
        logFor("dag-scheduler").info({
          event: "revive.loop_guard",
          attemptId: guarded.id,
          maxRevivalChain: MAX_REVIVAL_CHAIN,
          missionWorkspaceId: run.missionWorkspaceId,
          revivalCount: guarded.revivalCount,
          runId: run.id,
        });
        return null;
      }
      const runtimeEpoch = store.getRuntimeEpoch();
      const context = yield* callbacks.missionContext(run.missionWorkspaceId);
      const revivedTaskIds: string[] = [];
      const pendingWakeAttemptIds = new Set(
        store
          .listPendingWakes(run.id)
          .flatMap((wake) => (wake.attemptId === null ? [] : [wake.attemptId]))
      );
      let parkedFallbackQuestion: string | null = null;
      setRunStatus(run.id, "running");
      for (const attempt of interrupted) {
        if (store.countRunningAttempts(run.id) >= run.maxConcurrent) {
          logFor("dag-scheduler").info({
            event: "revive.capacity_skip",
            attemptId: attempt.id,
            maxConcurrent: run.maxConcurrent,
            runId: run.id,
          });
          continue;
        }
        const task = requireTask(attempt.taskId);
        const worktreeIntact =
          fs.existsSync(attempt.worktreePath) &&
          runGit(attempt.worktreePath, ["rev-parse", "--is-inside-work-tree"])
            .ok;
        if (!worktreeIntact) {
          store.settleAttemptCancelled({
            attemptId: attempt.id,
            lastError:
              "preserved worktree is missing; scheduling a fresh attempt with a new worktree",
          });
          setWorkerWorkspaceStatus(attempt.workerWorkspaceId, "archived");
          store.recordMessage({
            attemptId: attempt.id,
            body: "resume fallback: preserved worktree is missing; scheduling a fresh attempt",
            generation: run.consumerGeneration,
            kind: "progress",
            runId: run.id,
            sender: "leader",
            taskId: task.id,
          });
          continue;
        }
        const parked = task.status === "parked";
        const revived = store.reviveAttemptInPlace({
          attemptId: attempt.id,
          runtimeEpoch,
          to: parked ? "parked" : "starting",
        });
        workerWorkspaces.add(attempt.workerWorkspaceId);
        dispatchAttempts.set(attempt.workerWorkspaceId, attempt.id);
        store.recordMessage({
          attemptId: attempt.id,
          body: `revived attempt ${attempt.attemptNumber} in place after human Resume All`,
          generation: run.consumerGeneration,
          kind: "progress",
          runId: run.id,
          sender: "leader",
          taskId: task.id,
        });
        if (parked) {
          const question = latestWorkerQuestion(store, run.id, attempt.id);
          if (
            question !== undefined &&
            !pendingWakeAttemptIds.has(attempt.id)
          ) {
            parkedFallbackQuestion ??= question.body;
          }
          revivedTaskIds.push(task.id);
          continue;
        }
        const prompt = buildContinuationPrompt({
          attemptNumber: attempt.attemptNumber,
          missionBranch: context?.missionBranch ?? attempt.branch,
          ownedPaths: parseStringArray(task.ownedPathsJson),
          taskDescription: task.description,
          taskKey: task.key,
          taskTitle: task.title,
          worktreePath: attempt.worktreePath,
        });
        const delivery = yield* callbacks
          .startWorkerTurn(
            attempt.workerWorkspaceId,
            prompt,
            run.missionWorkspaceId
          )
          .pipe(
            Effect.map((value) => ({ ok: true as const, value })),
            Effect.catchCause((cause) =>
              Effect.succeed({ cause, ok: false as const })
            )
          );
        if (!delivery.ok) {
          yield* startFreshAttemptInPreservedWorktree({
            attempt,
            context,
            reason: `saved session could not be resumed: ${String(delivery.cause)}`,
            run,
            task,
          });
          revivedTaskIds.push(task.id);
          continue;
        }
        registerWatchdogAttempt({
          attemptId: attempt.id,
          task: revived.task,
          workerWorkspaceId: attempt.workerWorkspaceId,
        });
        if (delivery.value === "sent") {
          markWorkerDispatched(attempt.workerWorkspaceId);
        } else {
          logFor("dag-scheduler").info({
            event: "revive.queued",
            attemptId: attempt.id,
            runId: run.id,
          });
        }
        yield* callbacks.broadcastOrchestration(run.missionWorkspaceId);
        revivedTaskIds.push(task.id);
      }
      for (const wake of store.listPendingWakes(run.id)) {
        yield* callbacks
          .wakeLeader(run.missionWorkspaceId, wake.body, { wakeId: wake.id })
          .pipe(
            Effect.catchCause((cause) =>
              Effect.sync(() => {
                logFor("dag-scheduler").info({
                  event: "resume.wake_redrive_failed",
                  cause: String(cause),
                  wakeId: wake.id,
                });
              })
            )
          );
      }
      if (parkedFallbackQuestion !== null) {
        yield* callbacks.wakeLeader(
          run.missionWorkspaceId,
          `# Interrupted worker needs a Leader reply\n\nThe app restarted while this worker was parked. Its outstanding question is still unanswered:\n\n${parkedFallbackQuestion}`
        );
      }
      return revivedTaskIds;
    });

  const resumeRun = (missionWorkspaceId: string): Effect.Effect<void> =>
    resumeLock.withLock(
      missionWorkspaceId,
      Effect.gen(function* resumeRun() {
        const run = db
          .select()
          .from(orchestrationRuns)
          .where(eq(orchestrationRuns.missionWorkspaceId, missionWorkspaceId))
          .orderBy(desc(orchestrationRuns.createdAt), desc(sql`rowid`))
          .get();
        if (run === undefined) {
          return;
        }
        if (store.releaseParkedReview(run.id)) {
          logFor("dag-scheduler").info({
            event: "review.resumed",
            missionWorkspaceId,
            runId: run.id,
          });
          yield* drainReviewHandoffs();
          yield* callbacks.broadcastOrchestration(missionWorkspaceId);
          return;
        }
        if (run.status === "failed") {
          // A fully-failed run is terminal but revivable: Resume All flips it
          // back to `running` before the retries reset, so the run reads as
          // driven again instead of dead.
          setRunStatus(run.id, "running");
          logFor("dag-scheduler").info({
            event: "run.resume.revived",
            missionWorkspaceId,
            runId: run.id,
          });
        } else if (run.status === "interrupted") {
          const resumed = yield* resumeInterruptedAttempts(run);
          if (resumed === null) {
            return;
          }
        } else if (!SCHEDULABLE_RUN_STATUSES.includes(run.status)) {
          return;
        }
        // Runs started before spec files were committed on approve may still
        // carry them untracked in the Mission worktree: land them on the branch
        // best-effort so the re-cut worker worktrees inherit the spec.
        const context = yield* callbacks.missionContext(missionWorkspaceId);
        if (context !== null) {
          const specCommit = yield* mergeLock(missionWorkspaceId).withPermit(
            Effect.sync(() =>
              commitMissionSpecFiles({
                missionBranch: context.missionBranch,
                missionSlug: missionSlugFromId(missionWorkspaceId),
                missionWorktreePath: context.missionWorktreePath,
              })
            )
          );
          if (specCommit.ok && specCommit.committed) {
            logFor("dag-scheduler").info({
              event: "spec.commit",
              commitSha: specCommit.commitSha,
              missionWorkspaceId,
            });
          } else if (!specCommit.ok) {
            logFor("dag-scheduler").info({
              event: "spec.commit.failed",
              message: specCommit.message,
              missionWorkspaceId,
            });
          }
        }
        const failed = db
          .select()
          .from(orchestrationTasks)
          .where(
            and(
              eq(orchestrationTasks.runId, run.id),
              eq(orchestrationTasks.status, "failed")
            )
          )
          .all();
        const resetKeys: string[] = [];
        for (const task of failed) {
          // A failed row can still carry a live worker (a settlement that has
          // not landed yet): resetting it would spawn a second attempt.
          const live = store.liveAttemptForTask(task.id);
          if (live !== null) {
            logFor("dag-scheduler").info({
              event: "run.resume.skipped",
              liveAttemptId: live.id,
              taskId: task.id,
            });
            continue;
          }
          if ("ok" in retryTask(task)) {
            resetKeys.push(task.key);
          }
        }
        logFor("dag-scheduler").info({
          event: "run.resume",
          missionWorkspaceId,
          resetTasks: resetKeys,
          runId: run.id,
        });
        yield* scheduleReadyTasks(run.id).pipe(
          logSchedulerError("schedule", run.id)
        );
        yield* callbacks.broadcastOrchestration(missionWorkspaceId);
      })
    );

  /** Replaces one task with validated subtasks, re-pointing its edges. */
  const splitTask = (input: {
    readonly context: DagMissionContext | null;
    readonly run: OrchestrationRunRow;
    readonly subtasks: readonly NormalizedTaskSpec[];
    readonly task: OrchestrationTaskRow;
  }): CancelledTasks => {
    const incoming = db
      .select()
      .from(orchestrationTaskEdges)
      .where(
        and(
          eq(orchestrationTaskEdges.runId, input.run.id),
          eq(orchestrationTaskEdges.toTaskId, input.task.id)
        )
      )
      .all();
    const outgoing = db
      .select()
      .from(orchestrationTaskEdges)
      .where(
        and(
          eq(orchestrationTaskEdges.runId, input.run.id),
          eq(orchestrationTaskEdges.fromTaskId, input.task.id)
        )
      )
      .all();
    const upstreamCompleted = incoming.every((edge) => {
      const upstream = db
        .select({ status: orchestrationTasks.status })
        .from(orchestrationTasks)
        .where(eq(orchestrationTasks.id, edge.fromTaskId))
        .get();
      return upstream?.status === "completed";
    });

    const created: string[] = [];
    const createdAt = nowIso();
    for (const subtask of input.subtasks) {
      const taskId = randomUUID();
      created.push(taskId);
      db.insert(orchestrationTasks)
        .values({
          createdAt,
          description: subtask.description,
          failureCount: 0,
          harnessId: subtask.harnessId,
          id: taskId,
          key: subtask.key,
          maxRetries: subtask.maxRetries,
          outputSchemaJson: subtask.outputSchemaJson,
          ownedPathsJson: JSON.stringify(subtask.ownedPaths),
          resultArtifactId: null,
          role: subtask.role,
          runId: input.run.id,
          status: upstreamCompleted ? "ready" : "pending",
          title: subtask.title,
          todosJson: seedTodosJson(subtask.todos),
          updatedAt: createdAt,
        })
        .run();
      for (const edge of incoming) {
        db.insert(orchestrationTaskEdges)
          .values({
            fromTaskId: edge.fromTaskId,
            kind: edge.kind,
            runId: input.run.id,
            toTaskId: taskId,
          })
          .run();
      }
      for (const edge of outgoing) {
        db.insert(orchestrationTaskEdges)
          .values({
            fromTaskId: taskId,
            kind: edge.kind,
            runId: input.run.id,
            toTaskId: edge.toTaskId,
          })
          .run();
      }
    }

    // The replaced task's outgoing edges are re-pointed at its subtasks.
    for (const edge of outgoing) {
      db.delete(orchestrationTaskEdges)
        .where(
          and(
            eq(orchestrationTaskEdges.fromTaskId, input.task.id),
            eq(orchestrationTaskEdges.toTaskId, edge.toTaskId)
          )
        )
        .run();
    }
    const cancelled = cancelTaskTree({
      context: input.context,
      run: input.run,
      task: input.task,
    });
    return {
      taskIds: created,
      workerWorkspaceIds: cancelled.workerWorkspaceIds,
    };
  };

  /** Latest artifacts of the tasks this task directly depends on. */
  const upstreamPointers = (
    task: OrchestrationTaskRow
  ): readonly UpstreamArtifactPointer[] => {
    const incoming = db
      .select()
      .from(orchestrationTaskEdges)
      .where(
        and(
          eq(orchestrationTaskEdges.runId, task.runId),
          eq(orchestrationTaskEdges.toTaskId, task.id)
        )
      )
      .all();
    const pointers: UpstreamArtifactPointer[] = [];
    for (const edge of incoming) {
      const upstream = db
        .select()
        .from(orchestrationTasks)
        .where(eq(orchestrationTasks.id, edge.fromTaskId))
        .get();
      if (upstream === undefined) {
        continue;
      }
      const artifact =
        upstream.resultArtifactId === null
          ? null
          : artifactById(upstream.resultArtifactId);
      pointers.push({
        changedFiles:
          artifact === null ? [] : parseStringArray(artifact.changedFilesJson),
        key: upstream.key,
        outputJson: artifact?.outputJson ?? null,
        summary: artifact?.summary ?? upstream.description,
      });
    }
    return pointers;
  };

  const artifactById = (
    artifactId: string
  ): OrchestrationArtifactRow | null => {
    const row = db
      .select()
      .from(orchestrationArtifacts)
      .where(eq(orchestrationArtifacts.id, artifactId))
      .get();
    return row ?? null;
  };

  /** Inserts (or refreshes) the child `workspaces` row a worker turn runs in. */
  const createWorkerWorkspace = (input: {
    readonly branch: string;
    readonly context: DagMissionContext;
    readonly harnessId: string | null;
    readonly status: "in_progress" | "done";
    readonly task: OrchestrationTaskRow;
    readonly workerWorkspaceId: string;
    readonly worktreePath: string;
  }): void => {
    const now = nowIso();
    const existing = db
      .select({ id: workspaces.id })
      .from(workspaces)
      .where(eq(workspaces.id, input.workerWorkspaceId))
      .get();
    if (existing !== undefined) {
      db.update(workspaces)
        .set({
          branch: input.branch,
          status: input.status,
          updatedAt: now,
          worktreePath: input.worktreePath,
        })
        .where(eq(workspaces.id, input.workerWorkspaceId))
        .run();
      return;
    }
    db.insert(workspaces)
      .values({
        baseBranch: input.context.missionBranch,
        branch: input.branch,
        createdAt: now,
        goal: input.task.title,
        harnessId: input.harnessId,
        id: input.workerWorkspaceId,
        kind: "worker",
        name: `${input.task.title} · ${input.task.key}`,
        orchestrationTaskId: input.task.id,
        overridesProfile: 1,
        parentWorkspaceId: input.context.missionId,
        phase: "build",
        projectId: input.context.projectId,
        status: input.status,
        updatedAt: now,
        worktreePath: input.worktreePath,
      })
      .run();
  };

  /**
   * Removes one attempt's worktree and records the release, so the sweeper never
   * repeats the removal. A failed removal is logged, not thrown: the sweep
   * retries it, and the caller's job (settling the attempt) already finished.
   */
  const dropWorkerWorktree = (
    context: DagMissionContext,
    attempt: OrchestrationAttemptRow,
    options: { readonly keepBranch?: boolean } = {}
  ): void => {
    const removal = removeWorkerWorktree({
      keepBranch: options.keepBranch,
      projectRoot: context.projectRoot,
      workerBranch: attempt.branch,
      workerWorktreePath: attempt.worktreePath,
    });
    if (!removal.ok) {
      logFor("dag-scheduler").info({
        event: "worktree.remove_failed",
        attemptId: attempt.id,
        message: removal.message ?? null,
        worktreePath: attempt.worktreePath,
      });
      return;
    }
    store.markAttemptWorktreeReleased(attempt.id);
  };

  const taskKeyExists = (runId: string, key: string): boolean =>
    db
      .select({ id: orchestrationTasks.id })
      .from(orchestrationTasks)
      .where(
        and(
          eq(orchestrationTasks.runId, runId),
          eq(orchestrationTasks.key, key)
        )
      )
      .get() !== undefined;

  /** The final integration task of a `max` run, when it has one. */
  const wireTaskForRun = (runId: string): OrchestrationTaskRow | null => {
    const row = db
      .select()
      .from(orchestrationTasks)
      .where(
        and(
          eq(orchestrationTasks.runId, runId),
          eq(orchestrationTasks.role, WIRE_ROLE)
        )
      )
      .orderBy(asc(orchestrationTasks.createdAt))
      .get();
    return row ?? null;
  };

  const setRunStatus = (
    runId: string,
    status: OrchestrationRunStatus
  ): void => {
    db.update(orchestrationRuns)
      .set({
        ...(status === "completed" ? { completedAt: nowIso() } : {}),
        status,
      })
      .where(eq(orchestrationRuns.id, runId))
      .run();
    // A completed run has nobody left to wake: closing its briefs keeps the
    // ledger from claiming escalations are owed forever. A `failed` run keeps
    // its briefs — its escalation may still be queued behind a busy Leader
    // turn, and an undelivered brief must survive the next boot.
    if (status === "completed") {
      store.closePendingWakes(runId);
    }
  };

  /**
   * Closes a run whose settlement pass left it nothing to drive: every task
   * terminal with at least one `failed` makes the run itself `failed` — a
   * `running` row would claim work is still scheduled when only Resume All can
   * move it. All-`completed` runs stay with the existing completion path, and
   * all-`cancelled` runs keep their status so the cancellation stays visible.
   */
  const settleRunAfterTerminalPass = (runId: string): void => {
    const tasks = db
      .select()
      .from(orchestrationTasks)
      .where(eq(orchestrationTasks.runId, runId))
      .all();
    if (tasks.length === 0) {
      return;
    }
    if (tasks.some((task) => !TERMINAL_TASK_STATUSES.has(task.status))) {
      return;
    }
    const failedTasks = tasks.filter((task) => task.status === "failed");
    const [firstFailed] = failedTasks;
    if (firstFailed === undefined) {
      return;
    }
    const run = db
      .select()
      .from(orchestrationRuns)
      .where(eq(orchestrationRuns.id, runId))
      .get();
    if (run === undefined || !SCHEDULABLE_RUN_STATUSES.includes(run.status)) {
      return;
    }
    setRunStatus(run.id, "failed");
    store.recordMessage({
      attemptId: null,
      body: `run failed: every task settled, ${failedTasks.length} failed (${failedTasks
        .map((task) => `\`${task.key}\``)
        .join(", ")}) — Resume All revives the run`,
      generation: run.consumerGeneration,
      kind: "progress",
      runId: run.id,
      sender: "watchdog",
      taskId: firstFailed.id,
    });
    logFor("dag-scheduler").info({
      event: "run.failed_terminal",
      failedTasks: failedTasks.map((task) => task.key),
      runId: run.id,
    });
  };

  const setTaskStatus = (
    taskId: string,
    status: OrchestrationTaskStatus
  ): void => {
    db.update(orchestrationTasks)
      .set({ status, updatedAt: nowIso() })
      .where(eq(orchestrationTasks.id, taskId))
      .run();
  };

  /** Mirrors a finished attempt's outcome onto its child `workspaces` row. */
  const setWorkerWorkspaceStatus = (
    workerWorkspaceId: string,
    status: "done" | "archived"
  ): void => {
    db.update(workspaces)
      .set({ status, updatedAt: nowIso() })
      .where(eq(workspaces.id, workerWorkspaceId))
      .run();
  };

  /** The number the claim will mint, so the worktree name matches the row. */
  const nextAttemptNumber = (taskId: string): number =>
    store.nextAttemptNumber(taskId);

  const latestAttemptForWorker = (
    workerWorkspaceId: string
  ): OrchestrationAttemptRow | null => {
    const row = db
      .select()
      .from(orchestrationAttempts)
      .where(eq(orchestrationAttempts.workerWorkspaceId, workerWorkspaceId))
      .orderBy(NEWEST_ATTEMPT_FIRST)
      .get();
    return row ?? null;
  };

  const latestAttemptForTask = (
    taskId: string
  ): OrchestrationAttemptRow | null => {
    const row = db
      .select()
      .from(orchestrationAttempts)
      .where(eq(orchestrationAttempts.taskId, taskId))
      .orderBy(NEWEST_ATTEMPT_FIRST)
      .get();
    return row ?? null;
  };

  const activeAttemptForWorker = (
    workerWorkspaceId: string
  ): OrchestrationAttemptRow | null => {
    const row = db
      .select()
      .from(orchestrationAttempts)
      .where(
        and(
          eq(orchestrationAttempts.workerWorkspaceId, workerWorkspaceId),
          inArray(orchestrationAttempts.status, [
            ...SLOT_HOLDING_ATTEMPT_STATUSES,
          ])
        )
      )
      .orderBy(NEWEST_ATTEMPT_FIRST)
      .get();
    return row ?? null;
  };

  const cancellableAttemptForTask = (
    taskId: string
  ): OrchestrationAttemptRow | null => {
    const row = db
      .select()
      .from(orchestrationAttempts)
      .where(eq(orchestrationAttempts.taskId, taskId))
      .orderBy(NEWEST_ATTEMPT_FIRST)
      .get();
    if (row === undefined) {
      return null;
    }
    return CANCELLABLE_ATTEMPT_STATUSES.has(row.status) ? row : null;
  };

  const downstreamTasks = (
    runId: string,
    taskId: string
  ): readonly OrchestrationTaskRow[] => {
    const seen = new Set<string>();
    const queue = [taskId];
    const collected: OrchestrationTaskRow[] = [];
    while (queue.length > 0) {
      const current = queue.shift();
      if (current === undefined) {
        continue;
      }
      const edges = db
        .select()
        .from(orchestrationTaskEdges)
        .where(
          and(
            eq(orchestrationTaskEdges.runId, runId),
            eq(orchestrationTaskEdges.fromTaskId, current)
          )
        )
        .all();
      for (const edge of edges) {
        if (seen.has(edge.toTaskId)) {
          continue;
        }
        seen.add(edge.toTaskId);
        const downstream = db
          .select()
          .from(orchestrationTasks)
          .where(eq(orchestrationTasks.id, edge.toTaskId))
          .get();
        if (downstream !== undefined) {
          collected.push(downstream);
          queue.push(downstream.id);
        }
      }
    }
    return collected;
  };

  /** Resolves a task by row id or by its stable graph key inside one Mission. */
  const resolveTask = (
    missionWorkspaceId: string,
    taskIdOrKey: string
  ): OrchestrationTaskRow | null => {
    const run = db
      .select()
      .from(orchestrationRuns)
      .where(eq(orchestrationRuns.missionWorkspaceId, missionWorkspaceId))
      .orderBy(desc(orchestrationRuns.createdAt))
      .get();
    if (run === undefined) {
      return null;
    }
    const byId = db
      .select()
      .from(orchestrationTasks)
      .where(
        and(
          eq(orchestrationTasks.runId, run.id),
          eq(orchestrationTasks.id, taskIdOrKey)
        )
      )
      .get();
    if (byId !== undefined) {
      return byId;
    }
    const byKey = db
      .select()
      .from(orchestrationTasks)
      .where(
        and(
          eq(orchestrationTasks.runId, run.id),
          eq(orchestrationTasks.key, taskIdOrKey)
        )
      )
      .orderBy(asc(orchestrationTasks.createdAt))
      .get();
    return byKey ?? null;
  };

  const requireRun = (runId: string): OrchestrationRunRow => {
    const row = db
      .select()
      .from(orchestrationRuns)
      .where(eq(orchestrationRuns.id, runId))
      .get();
    if (row === undefined) {
      throw new Error(`orchestration run not found: ${runId}`);
    }
    return row;
  };

  const requireTask = (taskId: string): OrchestrationTaskRow => {
    const row = db
      .select()
      .from(orchestrationTasks)
      .where(eq(orchestrationTasks.id, taskId))
      .get();
    if (row === undefined) {
      throw new Error(`orchestration task not found: ${taskId}`);
    }
    return row;
  };

  const revParse = (cwd: string, ref: string): string | null => {
    const result = runGit(cwd, ["rev-parse", ref]);
    return result.ok ? result.stdout.trim() : null;
  };

  return {
    handleCompleteTask,
    handleManageTask,
    handleUserCancelledWorkerTurn,
    resumeRun,
    handleMessageLeader,
    handleMessageWorker,
    handleWatchdogOutput,
    handleWatchdogPermissionWait,
    handleWatchdogToolEvent,
    handleWorkerTurnEndedWithoutCompletion,
    isWorkerWorkspace,
    markWorkerDispatched,
    drainReviewHandoffs,
    recoverActiveRunsOnStartup,
    scheduleReadyTasks,
    snapshotForMission,
    startDagRun,
    handleReapedAttempts,
    sweepInactivity,
    updateWorkerTodos,
  };
};
