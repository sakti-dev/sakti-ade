/**
 * Wire protocol shared between the Effect v4 runtime (Electron Main) and the
 * SolidJS renderer. Frames travel over the WebSocket connection; the HTTP
 * side only serves paginated history reads.
 */

import type {
  TaskEdgeInput,
  TaskSpecInput,
} from "./orchestration/dag-graph.ts";

export type WorkspaceStatus =
  | "idle"
  | "streaming"
  | "interrupted"
  | "needs_approval";

export interface ChatSendCommand {
  readonly type: "chat.send";
  readonly workspaceId: string;
  readonly text: string;
}

export interface ChatCancelCommand {
  readonly type: "chat.cancel";
  readonly workspaceId: string;
}

export interface ChatQueueCommand {
  readonly type: "chat.queue";
  readonly workspaceId: string;
  readonly text: string;
}

export interface ChatSteerCommand {
  readonly type: "chat.steer";
  readonly workspaceId: string;
  /** Steers this queued message; defaults to the head of the queue. */
  readonly messageId?: string;
}

export interface ChatQueueEditCommand {
  readonly type: "chat.queueEdit";
  readonly messageId: string;
  readonly text: string;
}

export interface ChatQueueDeleteCommand {
  readonly type: "chat.queueDelete";
  readonly messageId: string;
}

export interface WorkspaceResumeCommand {
  readonly type: "workspace.resume";
  /**
   * Resumes these workspaces; defaults to every interrupted workspace. An
   * explicitly named Mission also revives a wedged orchestration run.
   */
  readonly workspaceIds?: readonly string[];
}

export interface WorkspaceSubscribeCommand {
  readonly type: "workspace.subscribe";
  readonly workspaceId: string;
}

/**
 * Composer config change (Model, Thinking, Permission mode). `configId` is the
 * ACP config option id (e.g. `model`, `thinking`, `mode`); `value` the chosen
 * option value. Persisted per workspace for model/thinking; applied live via
 * ACP `session/set_config_option` when a session is open.
 */
export interface WorkspaceSetConfigCommand {
  readonly type: "workspace.setConfig";
  readonly workspaceId: string;
  readonly configId: string;
  readonly value: string;
}

/**
 * Client permission mode. `full_access` spawns `agy` with
 * `--dangerously-skip-permissions` and auto-approves standard permission
 * requests server-side; `interaction_` permissions and `elicitation/create`
 * questions always wait for the user.
 */
export type PermissionMode = "ask" | "accept_edits" | "full_access";

/**
 * Mid-workspace harness switch (idle only). Tears down just that workspace's
 * ACP subprocess, keeps historical turn provenance in SQLite, clears the
 * stored `harness_session_id`, and seeds the new harness with a handoff.
 */
export interface WorkspaceSetHarnessCommand {
  readonly type: "workspace.setHarness";
  readonly workspaceId: string;
  readonly harnessId: string;
}

/**
 * Drops a workspace's local composer overrides and re-applies the active
 * Profile's config for its current role (`plan` | `specify` | `build` |
 * `review`), clearing `workspaces.overrides_profile`.
 */
export interface WorkspaceResetToProfileCommand {
  readonly type: "workspace.resetToProfile";
  readonly workspaceId: string;
}

/** One inline question field surfaced by `elicitation/create` forms. */
export interface QuestionFieldDto {
  readonly name: string;
  readonly label: string;
  readonly type: "text" | "choice" | "multi_select";
  readonly options?: readonly {
    readonly value: string;
    readonly label: string;
  }[];
  readonly placeholder?: string;
}

/**
 * Inline questionnaire carried by a permission card. Antigravity sends
 * `elicitation/create` requests (and `interaction_` permission fallbacks) for
 * `ask_question`; both render as the same interactive card.
 */
export interface PermissionQuestionDto {
  readonly message: string;
  readonly fields: readonly QuestionFieldDto[];
}

export interface PermissionReplyCommand {
  readonly type: "permission.reply";
  readonly permissionId: string;
  readonly optionId: string;
  /** Answers for an `elicitation` question card, keyed by field name. */
  readonly content?: Readonly<Record<string, string | readonly string[]>>;
}

/** Build execution mode selected at the Approve to Build gate. */
export type BuildExecutionMode = "seq" | "dag" | "max";

/** Mission lifecycle action triggered from the desktop UI. */
export type MissionAction =
  | "approve_mission"
  | "dismiss_mission"
  | "approve_build"
  | "complete_merge"
  | "mark_done"
  | "start_onboarding"
  | "archive";

/**
 * Mission action command; mirrors the `POST /workspaces/:id/*` HTTP routes so
 * the renderer can use whichever transport is already open.
 */
export interface MissionActionCommand {
  readonly type: "mission.action";
  readonly workspaceId: string;
  readonly action: MissionAction;
  readonly mode?: BuildExecutionMode;
  readonly baseBranch?: string;
  readonly commit?: boolean;
  readonly commitMessage?: string;
}

export interface TerminalInputCommand {
  readonly type: "terminal.input";
  readonly terminalId: string;
  readonly data: string;
}

export interface TerminalResizeCommand {
  readonly type: "terminal.resize";
  readonly terminalId: string;
  readonly cols: number;
  readonly rows: number;
}

export type ClientCommand =
  | ChatSendCommand
  | ChatCancelCommand
  | ChatQueueCommand
  | ChatSteerCommand
  | ChatQueueEditCommand
  | ChatQueueDeleteCommand
  | WorkspaceSubscribeCommand
  | WorkspaceSetConfigCommand
  | WorkspaceSetHarnessCommand
  | WorkspaceResetToProfileCommand
  | WorkspaceResumeCommand
  | MissionActionCommand
  | PermissionReplyCommand
  | TerminalInputCommand
  | TerminalResizeCommand;

export interface TurnAckEvent {
  readonly type: "turn.ack";
  readonly workspaceId: string;
  readonly turnId: string;
  readonly seq: number;
  readonly userBlockId: string;
  readonly timestamp?: number;
  /**
   * Prompt text of the turn. Always present from the current server; lets
   * clients open a turn for server-initiated prompts (auto-drain, steer,
   * `workspace.resume`) that had no optimistic local turn to bind to.
   */
  readonly userText?: string;
}

export interface BlockPayloadText {
  readonly kind: "text";
  readonly text: string;
}

export interface BlockPayloadThinking {
  readonly kind: "thinking";
  readonly text: string;
}

export type AcpToolKind =
  | "read"
  | "edit"
  | "delete"
  | "move"
  | "search"
  | "execute"
  | "think"
  | "fetch"
  | "command"
  | "other";

export interface BlockPayloadToolCall {
  readonly kind: "tool_call";
  readonly toolCallId: string;
  readonly title: string;
  readonly toolKind: AcpToolKind;
  readonly status: "pending" | "completed" | "error";
  readonly toolName?: string;
  readonly rawInput?: unknown;
  readonly output?: string;
  readonly exitCode?: number;
  readonly locations?: readonly {
    readonly path: string;
    readonly line?: number;
  }[];
}

export interface BlockPayloadPermission {
  readonly kind: "permission";
  readonly toolCallId: string;
  readonly title: string;
  readonly options: readonly {
    readonly optionId: string;
    readonly label: string;
  }[];
  /** `_meta["agy.security.warning"]` surfaced on permission cards. */
  readonly warning?: string;
  /** Inline `elicitation` / `interaction_` questionnaire, never auto-approved. */
  readonly question?: PermissionQuestionDto;
}

export interface BlockPayloadTurnError {
  readonly kind: "turn_error";
  readonly message: string;
}

export interface NoticeGateDto {
  readonly kind: "mission" | "build" | "onboarding" | "review";
  readonly outcome: "approved" | "dismissed" | "merged" | "done";
  readonly branch?: string;
  readonly mode?: string;
  readonly specTab?: "Proposal.md" | "Spec";
}

/**
 * Durable timeline notice/divider (e.g. `/compact` results, settled gate
 * checkpoints). Rendered inline in the chat timeline and persisted on reload.
 */
export interface BlockPayloadNotice {
  readonly kind: "notice";
  readonly tone: "info" | "warning" | "error";
  readonly label: string;
  readonly detail?: string;
  readonly gate?: NoticeGateDto;
}

export type BlockPayload =
  | BlockPayloadText
  | BlockPayloadThinking
  | BlockPayloadToolCall
  | BlockPayloadPermission
  | BlockPayloadTurnError
  | BlockPayloadNotice;

export interface AcpUpdateEvent {
  readonly type: "acp.update";
  readonly workspaceId: string;
  readonly turnId: string;
  /**
   * When present on a standalone notice block, the renderer splices the
   * notice turn immediately before `beforeTurnId` instead of attaching it to
   * the active turn (used for `Switched from X to Y` handoff dividers).
   */
  readonly beforeTurnId?: string;
  readonly seq: number;
  readonly blockId: string;
  readonly payload: BlockPayload;
  /**
   * True when the block is complete; settled blocks are never mutated again,
   * so the renderer can stop subscribing to their granularity.
   */
  readonly settled: boolean;
}

export interface TurnEndEvent {
  readonly type: "turn.end";
  readonly workspaceId: string;
  readonly turnId: string;
  readonly seq: number;
  readonly status: "completed" | "interrupted" | "cancelled" | "error";
  readonly timestamp?: number;
}

export type HarnessStartupPhase = "starting" | "mcp" | "resume" | "connecting";

export interface WorkspaceStatusEvent {
  readonly type: "workspace.status";
  readonly workspaceId: string;
  readonly status: WorkspaceStatus;
}

export interface WorkspaceHarnessPhaseEvent {
  readonly type: "workspace.harnessPhase";
  readonly workspaceId: string;
  readonly harnessId: string;
  readonly phase: HarnessStartupPhase | null;
}

export interface ExploreUpdateEvent {
  readonly type: "explore.update";
  readonly workspaceId: string;
  readonly exploreId: string;
  readonly toolCallId?: string;
  readonly status: "running" | "completed" | "error";
  readonly task: string;
  readonly targetCwd: string;
  readonly codedbActive: boolean;
  readonly harnessLabel: string;
  readonly modelLabel?: string;
  readonly blockId?: string;
  readonly settled?: boolean;
  readonly payload?: BlockPayload;
  readonly summary?: string;
  readonly durationMs?: number;
}

export interface PermissionRequestEvent {
  readonly type: "permission.request";
  readonly permissionId: string;
  readonly workspaceId: string;
  readonly turnId: string;
  readonly title: string;
  readonly options: readonly {
    readonly optionId: string;
    readonly label: string;
  }[];
  readonly warning?: string;
  readonly question?: PermissionQuestionDto;
}

export interface ServerErrorEvent {
  readonly type: "server.error";
  readonly workspaceId: string;
  readonly message: string;
}

export interface ServerReadyEvent {
  readonly type: "server.ready";
  readonly subscribedWorkspaces: readonly string[];
}

/** One selectable value of an ACP session config option. */
export interface ConfigOptionChoiceDto {
  readonly value: string;
  readonly name: string;
  readonly description?: string;
  /**
   * Vendor `_meta` extension carried on the choice; `thinkingLevels` mirrors
   * `_meta.thinking_levels` so Thinking options can be filtered per model.
   */
  readonly meta?: {
    readonly thinkingLevels?: readonly string[];
  };
}

/**
 * Normalized ACP session config option. `meta.thinkingLevels` carries the
 * per-model `_meta.thinking_levels` extension so the Thinking selector can
 * respect levels valid for the selected model.
 */
export interface ConfigOptionDto {
  readonly id: string;
  readonly name: string;
  readonly currentValue?: string;
  readonly options: readonly ConfigOptionChoiceDto[];
  readonly meta?: {
    readonly thinkingLevels?: readonly string[];
  };
}

/** Live selection derived from `configOptions` (`model`, `thinking`, `mode`). */
export interface WorkspaceConfigSelection {
  readonly modelId?: string;
  readonly thinkingLevel?: string;
  readonly mode?: string;
}

export interface WorkspaceConfigEvent {
  readonly type: "workspace.config";
  readonly workspaceId: string;
  readonly configOptions: readonly ConfigOptionDto[];
  readonly selected: WorkspaceConfigSelection;
  /** Harness the workspace runs on right now (`vibe-acp` | `antigravity`). */
  readonly harnessId: string;
  /** True when `chat.steer` dispatches a concurrent prompt (**Steer**). */
  readonly promptSteers: boolean;
  /**
   * True when this workspace pinned its own Harness/Model/Thinking instead of
   * following the active Profile's role config (`workspaces.overrides_profile`).
   */
  readonly overridesProfile: boolean;
}

export type HarnessSource = "builtin" | "registry" | "custom";
export type HarnessActiveSource = "override" | "path" | "managed";
export type HarnessInstallState =
  | "not_applicable"
  | "not_installed"
  | "installing"
  | "installed"
  | "failed";

export interface HarnessSkippedCandidateDto {
  readonly path: string;
  readonly reason: string;
  readonly blocked?: boolean | undefined;
}

export interface AcpRegistryAgentDto {
  readonly id: string;
  readonly name: string;
  readonly version: string;
  readonly description: string;
  readonly distribution: "binary" | "npx" | "uvx";
  readonly verified: boolean;
  readonly registered: boolean;
  readonly installState: HarnessInstallState;
  readonly icon?: string | null | undefined;
  readonly website?: string | null | undefined;
  readonly repository?: string | null | undefined;
}

export interface RegisterHarnessInput {
  readonly source: "registry" | "custom";
  readonly id?: string | undefined;
  readonly registryAgentId?: string | undefined;
  readonly label?: string | undefined;
  readonly command?: string | undefined;
  readonly args?: readonly string[] | undefined;
  readonly dialectId?: string | undefined;
}

export interface HarnessVerifyResultDto {
  readonly harnessId: string;
  readonly ok: boolean;
  readonly activeSource: HarnessActiveSource | null;
  readonly binaryPath: string | null;
  readonly detectedVersion: string | null;
  readonly reason?: string | undefined;
  readonly skippedCandidates: readonly HarnessSkippedCandidateDto[];
}

export interface HarnessInstallUpdatedEvent {
  readonly type: "harness.install.updated";
  readonly harnessId: string;
  readonly installState: HarnessInstallState;
  readonly managedVersion?: string | null | undefined;
  readonly error?: string | undefined;
}

/** One registered ACP harness plus its live availability/auth state. */
export interface HarnessAvailabilityDto {
  readonly id: string;
  readonly label: string;
  readonly available: boolean;
  readonly binaryPath: string | null;
  /** Display command, e.g. `vibe-acp` or `agy acp --disable-telemetry`. */
  readonly command: string;
  readonly promptSteers: boolean;
  /** Antigravity credentials are missing (`agy --login` required). */
  readonly signInRequired: boolean;
  /** Why a harness is unavailable (no executable, failed preflight). */
  readonly reason?: string;
  /**
   * Last discovered `configOptions` catalog (passive session cache or
   * **Refresh Models**). Empty until the harness answered `session/new`.
   */
  readonly configOptions: readonly ConfigOptionDto[];
  /** User binary override persisted in `harness_settings.binary_path`. */
  readonly binaryPathOverride?: string | null;
  readonly source?: HarnessSource | undefined;
  readonly verified?: boolean | undefined;
  readonly installable?: boolean | undefined;
  readonly installState?: HarnessInstallState | undefined;
  readonly activeSource?: HarnessActiveSource | null | undefined;
  readonly detectedVersion?: string | null | undefined;
  readonly managedVersion?: string | null | undefined;
  readonly managedBinaryPath?: string | null | undefined;
  readonly installError?: string | null | undefined;
  readonly skippedCandidates?:
    | readonly HarnessSkippedCandidateDto[]
    | undefined;
}

/** Coalesced ACP `usage_update`: `null` means unknown (never a 0 reset). */
export interface WorkspaceUsageEvent {
  readonly type: "workspace.usage";
  readonly workspaceId: string;
  readonly used: number | null;
  readonly size: number | null;
}

export interface QueuedMessageDto {
  readonly id: string;
  readonly workspaceId: string;
  readonly position: number;
  readonly text: string;
  readonly createdAt: string;
}

/** Full queue snapshot for one workspace, emitted on change and on subscribe. */
export interface QueueUpdatedEvent {
  readonly type: "queue.updated";
  readonly workspaceId: string;
  readonly messages: readonly QueuedMessageDto[];
}

export interface InterruptedWorkspaceDto {
  readonly workspaceId: string;
  readonly workspaceName: string;
  readonly turnId: string;
  readonly seq: number;
  readonly userText: string;
}

export interface ParkedReviewWorkspaceDto {
  readonly workspaceId: string;
  readonly workspaceName: string;
  readonly turnId: null;
}

/**
 * Snapshot of interrupted turns and parked reviews, emitted on connect and
 * after startup recovery, and refreshed after `workspace.resume`.
 */
export interface InterruptedSummaryEvent {
  readonly type: "interrupted.summary";
  readonly workspaces: readonly (InterruptedWorkspaceDto | ParkedReviewWorkspaceDto)[];
}

export type OrchestratorNodeRole = "leader" | "worker" | "wire" | "verify";
export type OrchestratorNodeStatus =
  | "waiting"
  | "active"
  | "done"
  | "failed"
  | "parked"
  | "interrupted";
export type OrchestratorNodeHealth = "healthy" | "asking" | "struggling";
export type OrchestratorEdgeState =
  | "waiting"
  | "active"
  | "active-amber"
  | "steering"
  | "done";

/** Progress of one ordered Work Slice **Todo** step. */
export type TaskTodoStatus = "pending" | "in_progress" | "completed";

/** One **Todo** of a Work Slice, as persisted and rendered on its node. */
export interface TaskTodoItemDto {
  readonly content: string;
  readonly status: TaskTodoStatus;
}

export interface OrchestratorNodeDto {
  readonly id: string;
  readonly role: OrchestratorNodeRole;
  readonly title: string;
  readonly subtitle: string;
  readonly status: OrchestratorNodeStatus;
  readonly branch: string | null;
  readonly detail: string | null;
  readonly workerWorkspaceId?: string;
  readonly missionStep?: "specify" | "build" | "verify";
  readonly health?: OrchestratorNodeHealth;
  readonly attemptNumber?: number;
  readonly lastAlert?: string;
  /** Ordered **Todos** of this Work Slice; omitted when the slice has none. */
  readonly todos?: readonly TaskTodoItemDto[];
}

export interface OrchestratorEdgeDto {
  readonly from: string;
  readonly to: string;
  readonly state: OrchestratorEdgeState;
}

/** Shared Orchestrator DAG snapshot consumed by Phase 1 (`seq`) and Phase 2 (`dag` / `max`). */
export interface MissionOrchestrationSnapshotDto {
  readonly awaitingResume?: boolean;
  readonly workspaceId: string;
  readonly mode: BuildExecutionMode;
  readonly phase: "specify" | "workers" | "wiring" | "verify" | "done";
  readonly nodes: readonly OrchestratorNodeDto[];
  readonly edges: readonly OrchestratorEdgeDto[];
}

export interface MissionOrchestrationUpdatedEvent {
  readonly type: "mission.orchestration.updated";
  readonly workspaceId: string;
  readonly snapshot: MissionOrchestrationSnapshotDto;
}

export type ServerEvent =
  | TurnAckEvent
  | AcpUpdateEvent
  | TurnEndEvent
  | WorkspaceStatusEvent
  | WorkspaceHarnessPhaseEvent
  | ExploreUpdateEvent
  | PermissionRequestEvent
  | ServerErrorEvent
  | ServerReadyEvent
  | QueueUpdatedEvent
  | InterruptedSummaryEvent
  | WorkspaceConfigEvent
  | WorkspaceUsageEvent
  | ProjectsChangedEvent
  | MissionOrchestrationUpdatedEvent
  | ScriptOutputEvent
  | ScriptStatusEvent
  | TerminalOutputEvent
  | TerminalStatusEvent
  | HarnessInstallUpdatedEvent;

export interface TurnSummaryDto {
  readonly id: string;
  readonly seq: number;
  readonly status:
    | "streaming"
    | "completed"
    | "interrupted"
    | "cancelled"
    | "error";
  readonly userText: string;
  readonly createdAt: string;
  readonly completedAt: string | null;
  readonly blocks: readonly BlockDto[];
}

export interface BlockDto {
  readonly id: string;
  readonly seq: number;
  readonly kind: BlockPayload["kind"];
  readonly payload: BlockPayload;
  readonly status: "streaming" | "settled";
  readonly createdAt?: string;
  readonly updatedAt?: string;
}

/**
 * Mission lifecycle phase. `onboarding` is the standalone workspace-setup
 * Mission, `specify` covers Todo + the **Approve to Build** gate,
 * `build`/`verify` are In Progress, and `done` covers Done/Archived.
 */
export type MissionPhase =
  | "onboarding"
  | "specify"
  | "build"
  | "verify"
  | "done";

/**
 * Scope/execution workflow for a Mission (`full` spec, `hotfix` fast path, or
 * the standalone `onboarding` workspace-setup run).
 */
export type MissionWorkflow = "full" | "hotfix" | "onboarding";

/**
 * Persisted **Approve Mission** gate staged on the project's Plan workspace
 * until the user confirms worktree allocation and starts `specify`.
 */
export interface ApproveMissionGateDto {
  readonly kind: "approve_mission";
  readonly name: string;
  readonly goal: string;
  readonly workflow?: MissionWorkflow;
  readonly branchPreview: string;
  readonly baseBranch: string;
  readonly harnessId: string | null;
  readonly requestedAt: string;
}

/**
 * Persisted **Approve to Build** gate: the Mission paused after its `specify`
 * turn until the user approves the plan in chat or `Plan.md`.
 */
export interface ApproveBuildGateDto {
  readonly kind: "approve_build";
  readonly specSummary: string;
  readonly shortSummary?: string;
  readonly branchName: string | null;
  readonly requestedAt: string;
  readonly recommendedMode?: BuildExecutionMode;
  readonly taskCount?: number;
  /** Validated task DAG `transition_mission({ to: "build" })` planned. */
  readonly tasks?: readonly TaskSpecInput[];
  readonly edges?: readonly TaskEdgeInput[];
}

/**
 * Persisted **Onboarding Complete** gate: the onboarding Mission paused after
 * calling `transition_mission({ to: "done" })` until the user confirms.
 */
export interface ApproveOnboardingGateDto {
  readonly kind: "approve_onboarding";
  readonly summary: string;
  readonly commitMessage?: string;
  readonly requestedAt: string;
}

export type MissionApprovalDto =
  | ApproveMissionGateDto
  | ApproveBuildGateDto
  | ApproveOnboardingGateDto;

export interface WorkspaceBranchesDto {
  readonly branches: readonly string[];
  readonly currentBranch: string | null;
}

/** Structured merge failure surfaced to the desktop (`in_review` recovery). */
export interface MissionConflictDto {
  readonly message: string;
  readonly conflicts: readonly string[];
}

export interface WorkspaceSummaryDto {
  readonly id: string;
  readonly projectId: string;
  readonly kind: "plan" | "mission";
  readonly name: string;
  readonly status: WorkspaceStatus;
  readonly nextSeq: number;
}

/**
 * Broadcast whenever a Mission row changes (created, gate opened, phase
 * advanced, merged, archived) so the sidebar, archived list, and chat view
 * re-read server state instead of drifting.
 */
export interface ProjectsChangedEvent {
  readonly type: "projects.changed";
  readonly projectId: string;
  readonly workspaceId?: string;
  readonly reason: MissionChangeReason;
}

export type MissionChangeReason =
  | "mission_created"
  | "mission_updated"
  | "mission_merged"
  | "mission_archived";

/** Persisted project row (`projects` table), served over HTTP. */
export interface ProjectDto {
  readonly id: string;
  readonly name: string;
  readonly rootPath: string;
  readonly defaultBranch: string | null;
  readonly createdAt: string;
  /** Null for rows written before migration 3 (legacy seed rows). */
  readonly updatedAt: string | null;
}

/**
 * Workspace classification: the pinned Plan of a project, a Mission worktree,
 * or a Mission-scoped `worker` worktree owned by one orchestration task.
 */
export type WorkspaceKind = "plan" | "mission" | "worker";

/** Persisted workspace row (`workspaces` table), served over HTTP. */
export interface WorkspaceRowDto {
  readonly id: string;
  readonly projectId: string;
  readonly kind: WorkspaceKind;
  readonly name: string;
  readonly status: "todo" | "in_progress" | "in_review" | "done" | "archived";
  readonly branch: string | null;
  readonly worktreePath: string | null;
  readonly phase: MissionPhase;
  readonly workflow?: MissionWorkflow;
  readonly baseBranch: string | null;
  readonly goal: string | null;
  readonly specSummary: string | null;
  readonly verifyRound: number;
  readonly pendingApproval: MissionApprovalDto | null;
  /** True when the workspace pinned custom Harness/Model/Thinking settings. */
  readonly overridesProfile: boolean;
}

export type ProjectWithWorkspacesDto = ProjectDto & {
  readonly workspaces: readonly WorkspaceRowDto[];
};

/** One Markdown spec/ticket file discovered inside `.agents/missions/<slug>/`. */
export interface MissionSpecFileDto {
  readonly path: string;
  readonly content: string;
}

/** Response from `GET /workspaces/:id/spec-files`. */
export interface WorkspaceSpecFilesDto {
  readonly dir: string;
  readonly files: readonly MissionSpecFileDto[];
}

/**
 * One role slot of a **Profile**: the harness it runs on plus the model and
 * thinking level it pins. `null` model/thinking means the harness default.
 */
export interface ProfileRoleConfig {
  readonly harnessId: string;
  readonly modelId: string | null;
  readonly thinkingLevel: string | null;
}

/**
 * The four roles a **Profile** assigns. `specify` is nullable: an unset
 * `specify` inherits the Profile's `plan` config.
 */
export interface ProfileRoles {
  readonly plan: ProfileRoleConfig;
  readonly specify: ProfileRoleConfig | null;
  readonly build: ProfileRoleConfig;
  readonly verify: ProfileRoleConfig;
}

export type ProfileRoleId = "plan" | "specify" | "build" | "verify";

/** Named, SQLite-persisted set of per-role harness/model/thinking choices. */
export interface ProfileDto {
  readonly id: string;
  readonly name: string;
  readonly isBuiltin: boolean;
  readonly roles: ProfileRoles;
  readonly createdAt: string;
  readonly updatedAt: string;
}

/** `GET /settings/profiles`: every Profile plus the active one. */
export interface SettingsProfilesDto {
  readonly activeProfileId: string;
  readonly profiles: readonly ProfileDto[];
}

/** Cached per-harness settings row (`harness_settings`). */
export interface HarnessSettingsDto {
  readonly harnessId: string;
  readonly binaryPath: string | null;
  readonly configOptions: readonly ConfigOptionDto[];
  readonly updatedAt: string | null;
}

export type ScriptMode = "task" | "service";

/** One named entry declared in a workspace's `.agents/sakti.json`. */
export interface ScriptLaunchDto {
  readonly name: string;
  readonly command: string;
  /** Optional subdirectory of the workspace cwd to run in. */
  readonly cwd?: string;
  /** `"service"` for long-running processes (`dev`); `"task"` for one-off checks. */
  readonly mode?: ScriptMode;
}

export type ScriptState = "idle" | "running" | "exited";

export interface ScriptStateDto {
  readonly script: string;
  readonly state: ScriptState;
  readonly exitCode?: number;
  readonly durationMs?: number;
}

export interface WorkspaceScriptsDto {
  readonly workspaceId: string;
  readonly scripts: readonly ScriptLaunchDto[];
  readonly states: readonly ScriptStateDto[];
}

/**
 * Onboarding inspection of a workspace directory: which v1 onboarding
 * artifacts already exist and which scripts are declared.
 */
export interface OnboardingStatusDto {
  readonly hasGitCommit: boolean;
  readonly hasAgentsMd: boolean;
  readonly hasAgentsScripts: boolean;
  readonly scripts: readonly ScriptLaunchDto[];
}

export interface ScriptOutputEvent {
  readonly type: "script.output";
  readonly workspaceId: string;
  readonly script: string;
  readonly data: string;
  readonly stream: "stdout" | "stderr";
}

export interface ScriptStatusEvent {
  readonly type: "script.status";
  readonly workspaceId: string;
  readonly script: string;
  readonly state: ScriptState;
  readonly exitCode?: number;
  readonly durationMs?: number;
}

export type TerminalKind = "shell" | "script";

export type TerminalStatus = "running" | "exited";

export interface TerminalSessionDto {
  readonly id: string;
  readonly workspaceId: string;
  readonly kind: TerminalKind;
  readonly scriptMode?: ScriptMode;
  readonly name: string;
  readonly command?: string;
  readonly cwd: string;
  readonly cols: number;
  readonly rows: number;
  readonly status: TerminalStatus;
  readonly exitCode?: number;
  readonly scrollback: string;
  readonly createdAt: number;
}

export interface WorkspaceTerminalsDto {
  readonly workspaceId: string;
  readonly terminals: readonly TerminalSessionDto[];
}

export interface TerminalOutputEvent {
  readonly type: "terminal.output";
  readonly workspaceId: string;
  readonly terminalId: string;
  readonly data: string;
}

export interface TerminalStatusEvent {
  readonly type: "terminal.status";
  readonly workspaceId: string;
  readonly terminalId: string;
  readonly status: TerminalStatus;
  readonly exitCode?: number;
  readonly deleted?: boolean;
}

/** Short git status badge shown next to a file in the **Files** inspector. */
export type FileGitFlag = "M" | "A" | "U" | "D" | "R";

export interface FileTreeFileDto {
  /** Workspace-relative path with forward slashes. */
  readonly path: string;
  /** Git status flag; `null` when the file matches `HEAD`. */
  readonly status: FileGitFlag | null;
}

/** Folder decoration: how many descendants currently carry a git change. */
export interface FileTreeFolderDto {
  readonly path: string;
  readonly changedCount: number;
}

/** `GET /workspaces/:id/files/tree`. */
export interface WorkspaceFileTreeDto {
  readonly workspaceId: string;
  /** Absolute workspace root, used to launch the external editor. */
  readonly root: string;
  readonly isGit: boolean;
  readonly files: readonly FileTreeFileDto[];
  readonly folders: readonly FileTreeFolderDto[];
}

export interface FileSearchMatchDto {
  readonly line: number;
  readonly column: number;
  readonly preview: string;
}

/** `Contents` search hits grouped per file (`GET .../files/search?q=`). */
export interface FileSearchGroupDto {
  readonly path: string;
  readonly matches: readonly FileSearchMatchDto[];
}

export interface FileSearchResultDto {
  readonly workspaceId: string;
  readonly query: string;
  /** True when the bounded result set dropped later matches. */
  readonly truncated: boolean;
  readonly groups: readonly FileSearchGroupDto[];
}

/** `GET /workspaces/:id/files/content?path=`. */
export interface FileContentDto {
  readonly path: string;
  /** Absolute path, used to launch the external editor. */
  readonly absolutePath: string;
  readonly size: number;
  readonly binary: boolean;
  readonly tooLarge: boolean;
  /** Code text; empty for binary or oversized files. */
  readonly content: string;
  readonly lineCount: number;
}

export type FileDiffScope = "working" | "branch";

/** `GET /workspaces/:id/files/diff?path=&scope=`. */
export interface FileDiffDto {
  readonly workspaceId: string;
  readonly path: string;
  readonly scope: FileDiffScope;
  /** Unified diff text; empty when the file has no changes in this scope. */
  readonly unified: string;
  readonly additions: number;
  readonly deletions: number;
  /** Base branch compared against for `scope=branch`; `null` otherwise. */
  readonly baseBranch: string | null;
}

/**
 * One discovered **System** source for the Context (Standard Memory) pane:
 * a repo instruction file, declarative project config, the active Sakti role
 * brief, or a live ACP command.
 */
export type WorkspaceContextItemKind =
  | "instruction"
  | "project_config"
  | "rule"
  | "skill"
  | "command"
  | "role_brief"
  | "acp_command";

export interface WorkspaceContextItemDto {
  readonly id: string;
  readonly kind: WorkspaceContextItemKind;
  readonly label: string;
  /** Workspace-relative path the **Open** button opens; null when not a file. */
  readonly path: string | null;
  /** Bounded body preview rendered inline when the accordion expands. */
  readonly preview: string;
  /** Full character count of the discovered body (not just the preview). */
  readonly chars: number;
  /** True when `preview` is a bounded view of a longer body. */
  readonly truncated: boolean;
  /** Sub-line: ACP command description, role phase, or discovery problem. */
  readonly detail: string | null;
}

/** One ACP `available_commands_update` entry reported for the workspace. */
export interface AcpAvailableCommandDto {
  readonly name: string;
  readonly description: string;
}

/** Which canonical SQLite payload a **History** accordion renders. */
export type WorkspaceHistoryRole = "user" | "tool" | "assistant" | "notice";

export interface WorkspaceHistoryItemDto {
  readonly id: string;
  readonly turnId: string;
  readonly turnSeq: number;
  readonly role: WorkspaceHistoryRole;
  /** `USER`, `TOOL · read`, `ASSISTANT`, or `COMPACTION`. */
  readonly label: string;
  readonly status: string;
  readonly chars: number;
  readonly preview: string;
  /** Expandable body: JSON for blocks, plain text for user prompts. */
  readonly payload: string;
  readonly payloadKind: "json" | "text";
}

/**
 * One estimated slice of the live ACP `used / size` window. ACP reports only
 * a total, so shares are computed from discovered character counts.
 */
export interface WorkspaceContextSegmentDto {
  readonly id: "system" | "user" | "assistant";
  readonly label: string;
  readonly chars: number;
  readonly tokens: number;
}

export interface WorkspaceContextUsageDto {
  readonly used: number | null;
  readonly size: number | null;
  /** Always true: the split is estimated from characters, never reported. */
  readonly estimated: true;
  readonly segments: readonly WorkspaceContextSegmentDto[];
}

/** `GET /workspaces/:id/context`: the **Context** (Standard Memory) pane. */
export interface WorkspaceContextDto {
  readonly workspaceId: string;
  readonly name: string;
  readonly kind: WorkspaceKind;
  /** Absolute workspace root (Mission worktree or project folder). */
  readonly root: string;
  readonly system: readonly WorkspaceContextItemDto[];
  readonly systemChars: number;
  readonly history: readonly WorkspaceHistoryItemDto[];
  readonly historyChars: number;
  readonly usage: WorkspaceContextUsageDto;
  readonly availableCommands: readonly AcpAvailableCommandDto[];
}

export const isClientCommand = (value: unknown): value is ClientCommand => {
  if (typeof value !== "object" || value === null || !("type" in value)) {
    return false;
  }
  const { type } = value as { type: unknown };
  return (
    type === "chat.send" ||
    type === "chat.cancel" ||
    type === "chat.queue" ||
    type === "chat.steer" ||
    type === "chat.queueEdit" ||
    type === "chat.queueDelete" ||
    type === "workspace.subscribe" ||
    type === "workspace.setConfig" ||
    type === "workspace.setHarness" ||
    type === "workspace.resetToProfile" ||
    type === "workspace.resume" ||
    type === "mission.action" ||
    type === "permission.reply" ||
    type === "terminal.input" ||
    type === "terminal.resize"
  );
};
