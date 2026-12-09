import { Schema } from "effect";
import type { Effect } from "effect";

import type { TaskEdgeInput, TaskSpecInput } from "../orchestration/dag-graph.ts";
import type {
  ApproveMissionGateDto,
  MissionWorkflow,
  TaskTodoItemDto,
  WorkspaceKind,
  WorkspaceRowDto,
} from "../protocol.ts";

/**
 * Mission lifecycle contract shared by the `/mcp` tool surface, the HTTP/WS
 * routes, and the `ChatHub` coordinator that actually drives worktrees and
 * ACP turns.
 */

export type McpWorkspaceKind = "plan" | "mission" | "worker";

/**
 * `/mcp` tool surface for a workspace kind: a **Plan** session delegates, a
 * **Mission** session owns its orchestration DAG, and a **worker** workspace
 * implements a single orchestration task and reports to its leader.
 */
export const mcpWorkspaceKindFor = (kind: WorkspaceKind): McpWorkspaceKind | null => kind;

/** Structured Mission failure; `code` keeps tool errors machine-readable. */
export class MissionError extends Schema.TaggedError<MissionError>()("MissionError", {
  code: Schema.String,
  message: Schema.String,
}) {}

export type MissionErrorCode =
  | "invalid_input"
  | "unknown_workspace"
  | "wrong_workspace_kind"
  | "unknown_mission"
  | "not_a_git_repository"
  | "worktree_creation_failed"
  | "invalid_transition"
  | "invalid_phase"
  | "merge_failed"
  | "contract_commit_failed"
  | "mission_archived";

export const missionError = (code: MissionErrorCode, message: string): MissionError =>
  new MissionError({ code, message });

/** `create_mission` tool input. */
export interface CreateMissionInput {
  readonly name: string;
  readonly goal: string;
  readonly workflow?: MissionWorkflow | undefined;
  readonly harnessId?: string | undefined;
}

/** `transition_mission` tool input. */
export interface TransitionMissionInput {
  /** `done` completes an `onboarding` Mission (setup finished). */
  readonly to: "build" | "verify" | "done";
  readonly specSummary?: string | undefined;
  readonly branchName?: string | undefined;
  readonly workflow?: MissionWorkflow | undefined;
  /** Concise Markdown summary of the completed onboarding run. */
  readonly summary?: string | undefined;
  /** Optional git commit message proposed when onboarding completes. */
  readonly commitMessage?: string | undefined;
  /** Task DAG planned by `dag`/`max` mode build turns. */
  readonly tasks?: readonly TaskSpecInput[] | undefined;
  readonly edges?: readonly TaskEdgeInput[] | undefined;
}

/** `message_worker` tool input: quick reply to a worker question, or a steer. */
export interface MessageWorkerInput {
  readonly workspaceId: string;
  readonly taskId: string;
  readonly message: string;
  readonly mode?: "reply" | "steer";
}

/** `launch_workers` tool input: freeze the contracts and fan out the DAG. */
export interface LaunchWorkersInput {
  /** What the Leader froze: schemas, DTOs, interfaces, stubs, and where they live. */
  readonly contractSummary: string;
  /** Repo-relative contract files committed on the Mission branch. */
  readonly contractFiles?: readonly string[] | undefined;
  /** Refined slices; `undefined` reuses the DAG planned at Approve to Build. */
  readonly tasks?: readonly TaskSpecInput[] | undefined;
  readonly edges?: readonly TaskEdgeInput[] | undefined;
}

/** The planned **Max Parallel** DAG a Mission holds while its Leader freezes contracts. */
export interface PendingMaxBuildPlan {
  readonly specSummary: string;
  readonly tasks: readonly TaskSpecInput[];
  readonly edges: readonly TaskEdgeInput[];
}

/** `launch_workers` tool outcome: the frozen commit and the started run. */
export interface LaunchWorkersResult {
  readonly mission: WorkspaceRowDto;
  readonly runId: string;
  readonly taskCount: number;
  readonly committed: boolean;
  readonly commitSha: string | null;
}

/** `manage_task` tool input: cancel, retry, or split one orchestration task. */
export interface ManageTaskInput {
  readonly workspaceId: string;
  readonly taskId: string;
  readonly action: "cancel" | "retry" | "split";
  readonly reason?: string;
  readonly subtasks?: readonly TaskSpecInput[];
}

/** `message_leader` tool input: a worker escalating to its Mission leader. */
export interface MessageLeaderInput {
  readonly workspaceId: string;
  readonly kind: "question" | "stuck" | "progress";
  readonly message: string;
}

/** `complete_task` tool input: a worker reporting its finished task. */
export interface CompleteTaskInput {
  readonly workspaceId: string;
  readonly summary: string;
  readonly outputJson?: Record<string, unknown>;
}

/** `update_todos` tool input: a worker's replacement checklist. */
export interface UpdateTodosInput {
  readonly workspaceId: string;
  readonly todos: readonly TaskTodoItemDto[];
}

/** `create_mission` tool outcome: stages an Approve Mission gate on Plan. */
export interface CreateMissionResult {
  readonly status: "awaiting_approval";
  readonly approval: ApproveMissionGateDto;
  readonly planWorkspace: WorkspaceRowDto;
}

/**
 * The executor the `/mcp` transport drives; implemented by `ChatHub` so the
 * transport stays free of Effect service wiring and is unit-testable.
 */
export interface ExploreInput {
  readonly task: string;
  readonly cwd?: string | undefined;
}

export interface ExploreResult {
  readonly summary: string;
  readonly targetCwd: string;
  readonly codedbActive: boolean;
  readonly durationMs: number;
}

export interface MissionToolExecutor {
  /** Called from Plan or Mission: runs a read-only explore subagent. */
  readonly explore?: (
    workspaceId: string,
    input: ExploreInput,
  ) => Effect.Effect<ExploreResult, MissionError>;
  /** Called from the project's Plan session: stages an Approve Mission gate. */
  readonly createMission: (
    planWorkspaceId: string,
    input: CreateMissionInput,
  ) => Effect.Effect<CreateMissionResult, MissionError>;
  readonly listMissions: (
    planWorkspaceId: string,
  ) => Effect.Effect<readonly WorkspaceRowDto[], MissionError>;
  readonly getMission: (
    workspaceId: string,
    missionId: string,
  ) => Effect.Effect<WorkspaceRowDto | null, MissionError>;
  readonly transitionMission: (
    workspaceId: string,
    input: TransitionMissionInput,
  ) => Effect.Effect<WorkspaceRowDto, MissionError>;
  /** Mission → worker: reply to a question, or steer the worker immediately. */
  readonly messageWorker: (
    workspaceId: string,
    input: MessageWorkerInput,
  ) => Effect.Effect<unknown, MissionError>;
  /** Mission → scheduler: cancel, retry, or split one orchestration task. */
  readonly manageTask: (
    workspaceId: string,
    input: ManageTaskInput,
  ) => Effect.Effect<unknown, MissionError>;
  /**
   * Mission (Leader) → scheduler: the read-only `orchestration_status` report
   * of this Mission's live run (or "no active orchestration run").
   */
  readonly orchestrationStatus: (
    workspaceId: string,
  ) => Effect.Effect<string, MissionError>;
  /**
   * Leader → scheduler (**Max Parallel · Contract-First**): commit the frozen
   * contracts on the Mission branch and start the parallel Work Slice DAG.
   */
  readonly launchWorkers: (
    workspaceId: string,
    input: LaunchWorkersInput,
  ) => Effect.Effect<LaunchWorkersResult, MissionError>;
  /** Worker → Mission: ask a question, report progress, or escalate being stuck. */
  readonly messageLeader: (
    workspaceId: string,
    input: MessageLeaderInput,
  ) => Effect.Effect<unknown, MissionError>;
  /** Worker → Mission: finish the task with a summary and optional JSON output. */
  readonly completeTask: (
    workspaceId: string,
    input: CompleteTaskInput,
  ) => Effect.Effect<unknown, MissionError>;
  /** Worker → Mission: replace this Work Slice's ordered **Todos**. */
  readonly updateTodos: (
    workspaceId: string,
    input: UpdateTodosInput,
  ) => Effect.Effect<readonly TaskTodoItemDto[], MissionError>;
}

/** One Mission action result: the row plus any structured merge conflict. */
export interface MissionActionOutcome {
  readonly mission: WorkspaceRowDto;
  readonly conflict?:
    | {
        readonly message: string;
        readonly conflicts: readonly string[];
      }
    | undefined;
}
