import { Schema } from "effect";
import type { Effect } from "effect";

import type {
  ApproveMissionGateDto,
  MissionWorkflow,
  WorkspaceKind,
  WorkspaceRowDto,
} from "../protocol.ts";

/**
 * Mission lifecycle contract shared by the `/mcp` tool surface, the HTTP/WS
 * routes, and the `ChatHub` coordinator that actually drives worktrees and
 * ACP turns.
 */

export type McpWorkspaceKind = "plan" | "mission";

/**
 * `/mcp` tool surface for a workspace kind. `worker` workspaces implement a
 * single orchestration task and get their own role-scoped tools, so they have
 * no Mission surface to expose.
 */
export const mcpWorkspaceKindFor = (kind: WorkspaceKind): McpWorkspaceKind | null =>
  kind === "worker" ? null : kind;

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
  | "merge_failed"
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
  readonly to: "build" | "review" | "done";
  readonly specSummary?: string | undefined;
  readonly branchName?: string | undefined;
  readonly workflow?: MissionWorkflow | undefined;
  /** Concise Markdown summary of the completed onboarding run. */
  readonly summary?: string | undefined;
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
export interface MissionToolExecutor {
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
