import { randomUUID } from "node:crypto";

import {
  Context,
  Deferred,
  Duration,
  Effect,
  Exit,
  Layer,
  Scope,
  Schema,
} from "effect";
import { ChildProcessSpawner } from "effect/process";
import type { Socket, SocketError } from "effect/socket/Socket";

import { normalizeAvailableCommands } from "../harness/acp-available-commands.ts";
import {
  connect,
  harnessCommand,
  type AcpConnection,
  type AcpConnectionError,
} from "../harness/acp-client.ts";
import {
  isThinkingConfigId,
  normalizeConfigOptions,
  selectedFromConfigOptions,
  withConfigValue,
} from "../harness/acp-config-options.ts";
import {
  extractSecurityWarning,
  isRecoverableSessionLoss,
  mapHarnessError,
  type AcpDialect,
  type AcpHarnessId,
} from "../harness/acp-dialect.ts";
import type {
  AcpMcpServer,
  AcpSessionStarted,
} from "../harness/acp-session-setup.ts";
import {
  AcpContextTimeline,
  toUsageEvent,
  type AcpContextUsage,
} from "../harness/context-timeline.ts";
import {
  createHarnessRegistry,
  type CreateHarnessRegistryOptions,
  type HarnessRegistry,
} from "../harness/harness-registry.ts";
import {
  HistoryStore,
  type MissionRowCreate,
  type WorkspaceConfigPrefs,
} from "../history/history-store.ts";
import {
  buildBuildPrompt,
  buildConflictRecoveryPrompt,
  buildReviewPrompt,
  buildSpecifyPrompt,
  extractReviewFindings,
  MAX_REVIEW_ROUNDS,
  parseReviewVerdict,
  type MissionPromptContext,
} from "../mission/mission-prompts.ts";
import {
  missionError,
  type CreateMissionInput,
  type MissionActionOutcome,
  type MissionError,
  type MissionToolExecutor,
  type TransitionMissionInput,
} from "../mission/mission-service.ts";
import {
  resolveProfileRole,
  roleForWorkspace,
} from "../profiles/profile-roles.ts";
import type {
  AcpAvailableCommandDto,
  AcpToolKind,
  BlockPayload,
  BlockPayloadNotice,
  ClientCommand,
  ConfigOptionDto,
  InterruptedWorkspaceDto,
  MissionAction,
  MissionApprovalDto,
  MissionChangeReason,
  HarnessAvailabilityDto,
  MissionConflictDto,
  PermissionMode,
  PermissionQuestionDto,
  ProfileDto,
  ProfileRoleConfig,
  ProfileRoleId,
  ProfileRoles,
  ProjectWithWorkspacesDto,
  QuestionFieldDto,
  ServerEvent,
  SettingsProfilesDto,
  WorkspaceRowDto,
} from "../protocol.ts";
import { ScriptRunner } from "../scripts/script-runner.ts";
import { readRangeDiff } from "../worktree/git.ts";
import {
  archiveMissionWorktree,
  createMissionWorktree,
  mergeMissionBranch,
  renameMissionBranch,
} from "../worktree/worktree-manager.ts";
import {
  cachedOptionsForHarness,
  createSettingsSurface,
  resolveInitialWorkspaceHarness,
} from "./settings-surface.ts";

export class ChatHubError extends Schema.TaggedError<ChatHubError>()(
  "ChatHubError",
  {
    message: Schema.String,
  }
) {}

/** Default wait for an in-flight `session/prompt` to unwind after cancel. */
const DEFAULT_CANCEL_UNWIND_TIMEOUT_MS = 3000;

const CONTINUATION_PROMPT_MAX_CHARS = 500;

/**
 * Compact prompt sent to a workspace whose latest turn ended `interrupted`
 * when it is resumed (single new turn; the harness side replays session state
 * via `session/load` or a fresh session + SQLite handoff).
 */
const buildContinuationPrompt = (info: InterruptedWorkspaceDto): string =>
  `The previous turn was interrupted by an application restart before it completed. Continue the original request from where it stopped without repeating completed work. Original request: ${info.userText.slice(0, CONTINUATION_PROMPT_MAX_CHARS)}`;

/** `/compact` (optionally with instructions) runs as an `absorbCompaction` turn. */
const isCompactionRequest = (text: string): boolean => {
  const trimmed = text.trim();
  return trimmed === "/compact" || trimmed.startsWith("/compact ");
};

/** Project row as returned by `HistoryStore.getProjectById`. */
type ProjectRow = ProjectWithWorkspacesDto;

interface Subscriber {
  readonly send: (event: ServerEvent) => Effect.Effect<void, unknown>;
}

interface ActiveTurn {
  turnId: string;
  /** Role brief of the Mission lifecycle turn this run belongs to. */
  missionStep?: "review" | undefined;
  /** Streamed agent text, used to read the Adversarial Review verdict. */
  transcript: string;
  cancelRequested: boolean;
  /** `/compact` turn: raw compaction chunks collapse into one notice block. */
  absorbCompaction: boolean;
  /** Failure detail captured from the failed prompt for the error notice. */
  compactionError?: string | undefined;
  compactionNoticeWritten: boolean;
  openBlocks: Map<
    "text" | "thinking",
    { readonly blockId: string; readonly seq: number }
  >;
  toolCalls: Map<string, Extract<BlockPayload, { kind: "tool_call" }>>;
}

interface AcpToolLocation {
  readonly path: string;
  readonly line?: number;
}

interface AcpUpdateFrame {
  readonly sessionUpdate?: string;
  readonly content?:
    | { readonly type?: string; readonly text?: string }
    | readonly unknown[];
  readonly toolCallId?: string;
  readonly title?: string;
  readonly name?: string;
  readonly kind?: string;
  readonly status?: string;
  readonly rawInput?: unknown;
  readonly rawOutput?: unknown;
  readonly locations?: readonly AcpToolLocation[];
  readonly options?: readonly {
    readonly optionId: string;
    readonly name: string;
  }[];
  // `usage_update`: coalesced context metrics (`null` = unknown).
  readonly used?: unknown;
  readonly size?: unknown;
  // `config_option_update`: single change or a full refreshed option list.
  readonly configId?: string;
  readonly value?: unknown;
  readonly configOptions?: unknown;
  // `available_commands_update`: the harness's current slash commands.
  readonly availableCommands?: unknown;
}

const asAcpToolStatus = (
  status: string | undefined
): "pending" | "completed" | "error" => {
  if (status === "completed") {
    return "completed";
  }
  if (status === "failed" || status === "error") {
    return "error";
  }
  return "pending";
};

/** Maps the ACP `mode` option value back onto the client permission mode. */
const FULL_ACCESS_MODE_VALUES = new Set([
  "full_access",
  "full-access",
  "fullAccess",
  "auto",
  "yolo",
]);

const ACCEPT_EDITS_MODE_VALUES = new Set([
  "accept_edits",
  "accept-edits",
  "acceptEdits",
]);

export const permissionModeFromAcpValue = (value: string): PermissionMode => {
  if (FULL_ACCESS_MODE_VALUES.has(value)) {
    return "full_access";
  }
  if (ACCEPT_EDITS_MODE_VALUES.has(value)) {
    return "accept_edits";
  }
  return "ask";
};

/** JSON-RPC result for an answered `elicitation/create` form request. */
const elicitationReply = (
  command: Extract<ClientCommand, { type: "permission.reply" }>
):
  | { readonly action: "accept"; readonly content: Record<string, string> }
  | {
      readonly action: "decline";
    } =>
  command.optionId === "accept"
    ? { action: "accept", content: command.content ?? {} }
    : { action: "decline" };

const ACP_TOOL_KINDS = new Set<AcpToolKind>([
  "read",
  "edit",
  "delete",
  "move",
  "search",
  "execute",
  "think",
  "fetch",
  "command",
  "other",
]);

const asToolKind = (kind: string | undefined): AcpToolKind =>
  kind && ACP_TOOL_KINDS.has(kind as AcpToolKind)
    ? (kind as AcpToolKind)
    : "other";

const extractToolOutput = (update: AcpUpdateFrame): string | undefined => {
  if (Array.isArray(update.content)) {
    const texts: string[] = [];
    for (const block of update.content) {
      if (
        block &&
        typeof block === "object" &&
        (block as { type?: unknown }).type === "content"
      ) {
        const inner = (
          block as { content?: { type?: unknown; text?: unknown } }
        ).content;
        if (inner?.type === "text" && typeof inner.text === "string") {
          texts.push(inner.text);
        }
      }
    }
    if (texts.length > 0) {
      return texts.join("\n");
    }
  }
  if (update.rawOutput === undefined || update.rawOutput === null) {
    return undefined;
  }
  if (typeof update.rawOutput === "string") {
    return update.rawOutput;
  }
  if (typeof update.rawOutput === "object") {
    const out = update.rawOutput as {
      stdout?: unknown;
      stderr?: unknown;
      error?: unknown;
    };
    if (typeof out.stdout === "string" || typeof out.stderr === "string") {
      return [out.stdout, out.stderr]
        .filter((v): v is string => typeof v === "string" && v.length > 0)
        .join("\n");
    }
    if (typeof out.error === "string") {
      return out.error;
    }
  }
  try {
    return JSON.stringify(update.rawOutput);
  } catch {
    return undefined;
  }
};

const extractExitCode = (rawOutput: unknown): number | undefined => {
  if (!rawOutput || typeof rawOutput !== "object") {
    return undefined;
  }
  const code = (rawOutput as { exitCode?: unknown }).exitCode;
  return typeof code === "number" && Number.isInteger(code) ? code : undefined;
};

const inferToolName = (
  update: AcpUpdateFrame,
  prevToolName: string | undefined,
  title: string,
  toolKind: AcpToolKind
): string | undefined => {
  if (typeof update.name === "string" && update.name.trim().length > 0) {
    return update.name.trim();
  }
  if (prevToolName) {
    return prevToolName;
  }
  const colonIdx = title.indexOf(":");
  if (colonIdx > 0) {
    const prefix = title.slice(0, colonIdx).trim();
    if (prefix.length > 0 && !prefix.includes(" ")) {
      return prefix;
    }
  }
  return toolKind === "execute"
    ? "bash"
    : toolKind === "other"
      ? undefined
      : toolKind;
};

const mergeToolCallPayload = (
  prev: Extract<BlockPayload, { kind: "tool_call" }> | undefined,
  update: AcpUpdateFrame
): Extract<BlockPayload, { kind: "tool_call" }> => {
  const title =
    update.title !== undefined && update.title.length > 0
      ? update.title
      : (prev?.title ?? "");
  const toolKind =
    update.kind !== undefined
      ? asToolKind(update.kind)
      : (prev?.toolKind ?? "other");
  const toolName = inferToolName(update, prev?.toolName, title, toolKind);
  const rawInput =
    update.rawInput !== undefined ? update.rawInput : prev?.rawInput;
  const output = extractToolOutput(update) ?? prev?.output;
  const exitCode = extractExitCode(update.rawOutput) ?? prev?.exitCode;
  const locations =
    update.locations && update.locations.length > 0
      ? update.locations
      : prev?.locations;

  return {
    kind: "tool_call",
    toolCallId: update.toolCallId ?? "",
    title,
    toolKind,
    status: asAcpToolStatus(update.status),
    ...(toolName !== undefined ? { toolName } : {}),
    ...(rawInput !== undefined ? { rawInput } : {}),
    ...(output !== undefined ? { output } : {}),
    ...(exitCode !== undefined ? { exitCode } : {}),
    ...(locations !== undefined ? { locations } : {}),
  };
};

/**
 * Persisted model/thinking preferences that still differ from the options the
 * harness reported, as `session/set_config_option` targets.
 */
const pendingConfigTargets = (
  options: readonly ConfigOptionDto[],
  prefs: WorkspaceConfigPrefs
): readonly { configId: string; value: string }[] => {
  const selected = selectedFromConfigOptions(options);
  const pending: { configId: string; value: string }[] = [];
  if (prefs.modelId !== null && selected.modelId !== prefs.modelId) {
    const modelOption = options.find((option) => option.id === "model");
    if (modelOption !== undefined) {
      pending.push({ configId: modelOption.id, value: prefs.modelId });
    }
  }
  if (
    prefs.thinkingLevel !== null &&
    selected.thinkingLevel !== prefs.thinkingLevel
  ) {
    const thinkingOption = options.find((option) =>
      isThinkingConfigId(option.id)
    );
    if (thinkingOption !== undefined) {
      pending.push({
        configId: thinkingOption.id,
        value: prefs.thinkingLevel,
      });
    }
  }
  return pending;
};

/**
 * Per-workspace `overrides_profile` cache: a workspace is "pinned" once the
 * composer changed its Harness/Model/Thinking, and un-pinned by
 * `workspace.resetToProfile`.
 */
const createOverrideTracker = (
  historyStore: Context.Service.Shape<typeof HistoryStore>,
  cache: Map<string, boolean>
): {
  readonly overridesProfileFor: (workspaceId: string) => Effect.Effect<boolean>;
  readonly setOverridesProfile: (
    workspaceId: string,
    overrides: boolean
  ) => Effect.Effect<void>;
} => ({
  overridesProfileFor: (workspaceId) => {
    const cached = cache.get(workspaceId);
    if (cached !== undefined) {
      return Effect.succeed(cached);
    }
    return Effect.gen(function* () {
      const stored = yield* Effect.orDie(
        historyStore.getWorkspaceOverridesProfile(workspaceId)
      );
      cache.set(workspaceId, stored);
      return stored;
    });
  },
  setOverridesProfile: (workspaceId, overrides) =>
    Effect.gen(function* () {
      cache.set(workspaceId, overrides);
      yield* Effect.orDie(
        historyStore.setWorkspaceOverridesProfile({ overrides, workspaceId })
      );
    }),
});

/**
 * Switches an idle workspace's harness while preserving the outgoing harness's
 * native session id for an accidental `A -> B -> A` switch-back before a turn
 * runs on `B`.
 */
const createWorkspaceHarnessSwitcher =
  (deps: {
    readonly historyStore: Context.Service.Shape<typeof HistoryStore>;
    readonly harnesses: HarnessRegistry;
    readonly recycleConnection: (workspaceId: string) => Effect.Effect<void>;
    readonly harnessByWorkspace: Map<string, AcpHarnessId>;
    readonly configByWorkspace: Map<string, readonly ConfigOptionDto[]>;
    readonly timelines: Map<string, AcpContextTimeline>;
    readonly initializedSessions: Set<string>;
    readonly previousSessionByWorkspace: Map<
      string,
      { readonly harnessId: AcpHarnessId; readonly harnessSessionId: string }
    >;
  }) =>
  (
    workspaceId: string,
    nextHarnessId: AcpHarnessId,
    options?: { readonly clearPrefs?: boolean | undefined }
  ): Effect.Effect<void> =>
    Effect.gen(function* () {
      const {
        configByWorkspace,
        harnessByWorkspace,
        harnesses,
        historyStore,
        initializedSessions,
        previousSessionByWorkspace,
        recycleConnection,
        timelines,
      } = deps;
      const currentSession = yield* Effect.orDie(
        historyStore.getWorkspaceSession(workspaceId)
      );
      yield* recycleConnection(workspaceId);
      harnessByWorkspace.set(workspaceId, nextHarnessId);
      configByWorkspace.delete(workspaceId);
      timelines.delete(workspaceId);
      initializedSessions.delete(workspaceId);

      const stashed = previousSessionByWorkspace.get(workspaceId);
      let restoredSessionId: string | null = null;
      if (stashed !== undefined && stashed.harnessId === nextHarnessId) {
        restoredSessionId = stashed.harnessSessionId;
        previousSessionByWorkspace.delete(workspaceId);
      } else if (
        stashed === undefined &&
        currentSession?.harnessId != null &&
        currentSession.harnessSessionId != null
      ) {
        previousSessionByWorkspace.set(workspaceId, {
          harnessId: harnesses.normalize(currentSession.harnessId),
          harnessSessionId: currentSession.harnessSessionId,
        });
      }

      yield* Effect.orDie(
        historyStore.setWorkspaceSession({
          harnessId: nextHarnessId,
          harnessSessionId: restoredSessionId,
          workspaceId,
        })
      );
      if (options?.clearPrefs === true) {
        yield* Effect.orDie(
          historyStore.setWorkspaceRoleConfig({
            harnessId: nextHarnessId,
            modelId: null,
            thinkingLevel: null,
            workspaceId,
          })
        );
      }
    });

export class ChatHub extends Context.Service<
  ChatHub,
  {
    readonly subscribe: (
      subscriber: Subscriber
    ) => Effect.Effect<void, never, Scope.Scope>;
    readonly registerConnection: (
      socket: Socket,
      readCommand: (chunk: string | Uint8Array) => ClientCommand | undefined
    ) => Effect.Effect<
      void,
      SocketError,
      ChildProcessSpawner.ChildProcessSpawner
    >;
    readonly broadcast: (event: ServerEvent) => Effect.Effect<void>;
    readonly handleCommand: (
      command: ClientCommand
    ) => Effect.Effect<void, never, ChildProcessSpawner.ChildProcessSpawner>;
    /** `/mcp` tool surface: Plan delegates, Mission reports its lifecycle. */
    readonly missionTools: MissionToolExecutor;
    /** Desktop Mission actions (approve, merge, mark done, archive). */
    readonly missionAction: (
      workspaceId: string,
      action: MissionAction
    ) => Effect.Effect<
      MissionActionOutcome,
      MissionError,
      ChildProcessSpawner.ChildProcessSpawner
    >;
    /** Mission row for HTTP/MCP reads; null when the id is unknown. */
    readonly getMissionRow: (
      workspaceId: string
    ) => Effect.Effect<WorkspaceRowDto | null>;
    /** Registered harnesses, availability/auth, and cached model catalogs. */
    readonly harnessAvailability: () => Effect.Effect<
      readonly HarnessAvailabilityDto[],
      never,
      ChildProcessSpawner.ChildProcessSpawner
    >;
    /** `GET /settings/profiles`: every Profile plus the active one. */
    readonly settingsProfiles: () => Effect.Effect<SettingsProfilesDto, never>;
    readonly createProfile: (input: {
      readonly name: string;
      readonly roles: ProfileRoles;
    }) => Effect.Effect<ProfileDto, never>;
    /** Null when the id is unknown. */
    readonly updateProfile: (input: {
      readonly profileId: string;
      readonly name?: string | undefined;
      readonly roles?: ProfileRoles | undefined;
    }) => Effect.Effect<ProfileDto | null, never>;
    readonly deleteProfile: (
      profileId: string
    ) => Effect.Effect<boolean, never>;
    /** Selects the active Profile; false when the id is unknown. */
    readonly setActiveProfile: (
      profileId: string
    ) => Effect.Effect<boolean, never>;
    /**
     * `PUT /harnesses/:id/binary-path`: persists the override, refreshes the
     * registry candidates, and returns the new availability snapshot.
     */
    readonly setHarnessBinaryPath: (
      harnessId: string,
      binaryPath: string | null
    ) => Effect.Effect<readonly HarnessAvailabilityDto[], never>;
    /**
     * `POST /harnesses/:id/discover` (**Refresh Models**): one ephemeral
     * `initialize` + `session/new` probe, cached and returned.
     */
    readonly discoverHarness: (
      harnessId: string
    ) => Effect.Effect<
      readonly ConfigOptionDto[],
      never,
      ChildProcessSpawner.ChildProcessSpawner
    >;
    /**
     * Applies the active Profile's `plan` role to a freshly created Plan
     * workspace (only while it still has no harness/session of its own).
     */
    readonly applyPlanProfileDefaults: (
      workspaceId: string
    ) => Effect.Effect<void, never>;
    /**
     * Live ACP `available_commands_update` list for one workspace (empty until
     * the harness reports its slash commands).
     */
    readonly availableCommands: (
      workspaceId: string
    ) => Effect.Effect<readonly AcpAvailableCommandDto[]>;
    /** Last coalesced ACP `usage_update` for one workspace; null when unknown. */
    readonly contextUsage: (
      workspaceId: string
    ) => Effect.Effect<AcpContextUsage | null>;
  }
>()("@sakti/ChatHub") {
  static readonly layer = (options: {
    /**
     * Default harness executable, or a `.ts`/`.js`/`.mjs` harness script that
     * stands in for both registered harnesses (tests, custom harnesses).
     */
    readonly harnessScriptPath?: string | undefined;
    /** Harness registry tuning (binary overrides, injected preflight probe). */
    readonly harnessOptions?:
      | Omit<CreateHarnessRegistryOptions, "harnessScriptPath">
      | undefined;
    /** Root for managed Mission worktrees (`<userData>/worktrees`). */
    readonly worktreesRoot: string;
    /** Built-in `/mcp` server advertised on ACP `session/new`. */
    readonly mcpServersFor?:
      | ((workspaceId: string) => readonly AcpMcpServer[])
      | undefined;
    readonly cancelUnwindTimeoutMs?: number | undefined;
  }): Layer.Layer<
    ChatHub,
    never,
    HistoryStore | ScriptRunner | ChildProcessSpawner.ChildProcessSpawner
  > =>
    Layer.effect(
      ChatHub,
      Effect.gen(function* () {
        const historyStore = yield* HistoryStore;
        const scriptRunner = yield* ScriptRunner;
        // Captured so Mission helpers can fork turns without leaking the
        // spawner requirement into the `/mcp` transport signature.
        const spawner = yield* ChildProcessSpawner.ChildProcessSpawner;
        // Turn fibers outlive the WS request that spawned them: fork onto the
        // hub's own layer scope, torn down only when the layer closes.
        const hubScope = yield* Scope.Scope;

        const subscribers = new Set<Subscriber>();
        const activeTurns = new Map<string, ActiveTurn>();
        /** Live ACP subprocess plus the dialect and spawn-time permission flags. */
        interface WorkspaceConnection {
          readonly connection: AcpConnection;
          readonly harnessId: AcpHarnessId;
          readonly dialect: AcpDialect;
          /** Spawned with `--dangerously-skip-permissions` (`agy` full access). */
          readonly launchedWithSkipPermissions: boolean;
        }

        interface PendingPermission {
          readonly workspaceId: string;
          readonly turnId: string;
          readonly payload: Extract<BlockPayload, { kind: "permission" }>;
          readonly deferred: Deferred.Deferred<unknown>;
          /**
           * `request` answers a `session/request_permission` frame;
           * `elicitation` answers an `elicitation/create` question form.
           */
          readonly kind: "request" | "elicitation";
          claimed: boolean;
        }

        const connections = new Map<string, WorkspaceConnection>();
        const connectionScopes = new Map<string, Scope.Closeable>();
        const pendingPermissions = new Map<string, PendingPermission>();
        const reattachingWorkspaces = new Set<string>();
        const initializedSessions = new Set<string>();
        // When `build` calls `/mcp transition_mission({ to: "review" })`
        // inside its own active turn, defer launching the fresh review session
        // until that build turn unwinds in `endTurn` instead of killing it
        // mid-HTTP response.
        const pendingReviews = new Set<string>();
        // One deferred per in-flight `session/prompt`, keyed by turnId and
        // resolved when that turn's prompt unwinds (success or failure).
        // `unwindingByWorkspace` tracks the per-workspace turnId whose prompt
        // has not yet unwound, so a replacement turn (cancel + immediate
        // re-send) can wait for — or recycle — the harness before prompting
        // instead of interleaving prompts or tripping the old watchdog.
        // The verdict matters: a prompt that unwound on its own ("unwound")
        // can be followed by a new prompt on the same warm harness, while one
        // released by a recycle ("recycled") must start on a fresh subprocess.
        const unwinds = new Map<
          string,
          Deferred.Deferred<"unwound" | "recycled">
        >();
        const unwindingByWorkspace = new Map<string, string>();
        // Turns whose prompt was force-released by a recycle: their unwind is
        // *not* a graceful unwind, so the replacement turn must spawn a fresh
        // subprocess instead of reusing the half-dead one.
        const recycledTurns = new Set<string>();
        const cancelUnwindTimeoutMs =
          options.cancelUnwindTimeoutMs ?? DEFAULT_CANCEL_UNWIND_TIMEOUT_MS;
        // Per-harness binary overrides live in SQLite (`harness_settings`), so
        // they win over PATH discovery without any Settings plumbing.
        const storedOverrides = yield* Effect.orDie(
          historyStore.harnessBinaryOverrides()
        );
        const harnesses = createHarnessRegistry({
          ...options.harnessOptions,
          ...(options.harnessScriptPath === undefined
            ? {}
            : { harnessScriptPath: options.harnessScriptPath }),
          binaryOverrides: {
            ...storedOverrides,
            ...(options.harnessOptions?.binaryOverrides ?? {}),
          },
        });
        // Per-workspace harness + permission mode. Both are hydrated from
        // SQLite on subscribe/first turn, and reset by `workspace.setHarness`.
        const harnessByWorkspace = new Map<string, AcpHarnessId>();
        const permissionModeByWorkspace = new Map<string, PermissionMode>();
        // A `full_access` -> restricted downgrade must recycle only that
        // workspace's subprocess, and only once its in-flight turn unwinds.
        const pendingRecycles = new Set<string>();
        // Like Orca's staged `pendingProviderSwitch`: a Profile update or
        // activation while a turn streams waits until the turn goes idle.
        const pendingProfileSync = new Set<string>();
        // Preserves the outgoing harness's native session id across an idle
        // A -> B -> A switch-back before any turn opens a session on B.
        const previousSessionByWorkspace = new Map<
          string,
          {
            readonly harnessId: AcpHarnessId;
            readonly harnessSessionId: string;
          }
        >();
        // Concurrent steering (`promptSteers` dialects): the workspace keeps its
        // active turn while a second `session/prompt` runs alongside it. The
        // steered turn is registered here until it is promoted (the active
        // prompt finished) or settles on its own.
        const steeringTurns = new Map<string, string>();
        const steeringActive = new Map<string, ActiveTurn>();

        // Per-workspace usage coalescing and the last-known session config
        // options (display cache; refreshed on every session open).
        const timelines = new Map<string, AcpContextTimeline>();
        const configByWorkspace = new Map<string, readonly ConfigOptionDto[]>();
        // Live ACP `available_commands_update` cache: the harness owns the
        // slash-command list, and the Context pane replays it over HTTP.
        const commandsByWorkspace = new Map<
          string,
          readonly AcpAvailableCommandDto[]
        >();
        // True once a workspace pinned its own Harness/Model/Thinking; hydrated
        // lazily from `workspaces.overrides_profile` and cleared by
        // `workspace.resetToProfile`.
        const overridesProfileByWorkspace = new Map<string, boolean>();

        const harnessIdFor = (workspaceId: string): AcpHarnessId =>
          harnessByWorkspace.get(workspaceId) ?? harnesses.defaultHarnessId;

        const dialectForWorkspace = (workspaceId: string): AcpDialect =>
          harnesses.dialect(harnessIdFor(workspaceId));

        const permissionModeFor = (workspaceId: string): PermissionMode =>
          permissionModeByWorkspace.get(workspaceId) ?? "ask";

        /**
         * Resolves the workspace's harness (and permission mode) from SQLite
         * the first time it is needed, so a workspace switched or parked in
         * `full_access` before an app restart keeps its dialect
         * (`promptSteers`, `compactionUsageIsStale`) and spawn flag.
         */
        const hydrateWorkspaceState = (
          workspaceId: string
        ): Effect.Effect<AcpHarnessId> =>
          Effect.gen(function* () {
            const cached = harnessByWorkspace.get(workspaceId);
            if (cached !== undefined) {
              return cached;
            }
            const session = yield* Effect.orDie(
              historyStore.getWorkspaceSession(workspaceId)
            );
            const harnessId =
              session?.harnessId != null
                ? harnesses.normalize(session.harnessId)
                : yield* resolveInitialWorkspaceHarness({
                    harnesses,
                    historyStore,
                    overridesProfileFor,
                    workspaceId,
                  });
            harnessByWorkspace.set(workspaceId, harnessId);
            if (!permissionModeByWorkspace.has(workspaceId)) {
              const stored = yield* Effect.orDie(
                historyStore.getWorkspacePermissionMode(workspaceId)
              );
              if (stored !== null) {
                permissionModeByWorkspace.set(workspaceId, stored);
              }
            }
            return harnessId;
          });

        const persistPermissionMode = (
          workspaceId: string,
          mode: PermissionMode
        ): Effect.Effect<void> =>
          Effect.orDie(
            historyStore.setWorkspacePermissionMode(workspaceId, mode)
          );

        const { overridesProfileFor, setOverridesProfile } =
          createOverrideTracker(historyStore, overridesProfileByWorkspace);

        /** Active Profile, or null when every Profile was deleted. */
        const readActiveProfile = (): Effect.Effect<ProfileDto | null> =>
          Effect.orDie(historyStore.getActiveProfile());

        /** One role of the active Profile (`specify` inherits `plan`). */
        const profileRoleConfig = (
          roleId: ProfileRoleId
        ): Effect.Effect<ProfileRoleConfig | null> =>
          Effect.gen(function* () {
            const profile = yield* readActiveProfile();
            return profile === null
              ? null
              : resolveProfileRole(profile.roles, roleId);
          });

        const broadcast = (event: ServerEvent): Effect.Effect<void> =>
          Effect.forEach(
            [...subscribers],
            (subscriber) => Effect.ignore(subscriber.send(event)),
            {
              discard: true,
            }
          );

        const subscribe = (
          subscriber: Subscriber
        ): Effect.Effect<void, never, Scope.Scope> =>
          Effect.acquireRelease(
            Effect.sync(() => {
              subscribers.add(subscriber);
            }),
            () =>
              Effect.sync(() => {
                subscribers.delete(subscriber);
              })
          );

        const settleOpenBlock = (
          active: ActiveTurn,
          kind: "text" | "thinking"
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const open = active.openBlocks.get(kind);
            if (open === undefined) {
              return;
            }
            yield* Effect.orDie(historyStore.settleBlock(open.blockId));
            active.openBlocks.delete(kind);
          });

        const handleChunk = (
          workspaceId: string,
          active: ActiveTurn,
          kind: "text" | "thinking",
          text: string
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            if (text.length === 0) {
              return;
            }
            if (kind === "text") {
              // Mission review turns are judged by their streamed text.
              active.transcript += text;
            }
            const otherKind = kind === "text" ? "thinking" : "text";
            yield* settleOpenBlock(active, otherKind);
            const payload: BlockPayload =
              kind === "text"
                ? { kind: "text", text }
                : { kind: "thinking", text };
            const open = active.openBlocks.get(kind);
            if (open === undefined) {
              const written = yield* Effect.orDie(
                historyStore.appendStreamingBlock(
                  workspaceId,
                  active.turnId,
                  kind,
                  payload
                )
              );
              active.openBlocks.set(kind, {
                blockId: written.blockId,
                seq: written.seq,
              });
              yield* broadcast({
                type: "acp.update",
                workspaceId,
                turnId: active.turnId,
                seq: written.seq,
                blockId: written.blockId,
                payload,
                settled: false,
              });
              return;
            }
            yield* Effect.orDie(
              historyStore.appendToStreamingBlock(open.blockId, payload)
            );
            yield* broadcast({
              type: "acp.update",
              workspaceId,
              turnId: active.turnId,
              seq: open.seq,
              blockId: open.blockId,
              payload,
              settled: false,
            });
          });

        const handleToolCall = (
          workspaceId: string,
          active: ActiveTurn,
          update: AcpUpdateFrame
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            if (update.toolCallId === undefined) {
              return;
            }
            // Close any preceding text/thinking block so prose after tool calls
            // gets its own blockId/seq instead of appending to pre-tool prose.
            yield* settleOpenBlock(active, "thinking");
            yield* settleOpenBlock(active, "text");
            const payload = mergeToolCallPayload(
              active.toolCalls.get(update.toolCallId),
              update
            );
            active.toolCalls.set(update.toolCallId, payload);
            console.log("[chat-hub] tool_call", {
              workspaceId,
              toolCallId: payload.toolCallId,
              toolName: payload.toolName,
              title: payload.title,
              toolKind: payload.toolKind,
              status: payload.status,
            });
            const written = yield* Effect.orDie(
              historyStore.upsertToolBlock(
                workspaceId,
                active.turnId,
                update.toolCallId,
                payload
              )
            );
            yield* broadcast({
              type: "acp.update",
              workspaceId,
              turnId: active.turnId,
              seq: written.seq,
              blockId: written.blockId,
              payload,
              settled: payload.status !== "pending",
            });
          });

        const handlePermissionRequest = (
          workspaceId: string,
          active: ActiveTurn,
          update: AcpUpdateFrame
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const permissionOptions = (update.options ?? []).map((option) => ({
              optionId: option.optionId,
              label: option.name,
            }));
            const permissionId = yield* Effect.orDie(
              historyStore.createPendingPermission({
                workspaceId,
                turnId: active.turnId,
                toolCallId: update.toolCallId ?? "",
                title: update.title ?? "Permission required",
                options: permissionOptions,
              })
            );
            yield* broadcast({
              type: "permission.request",
              permissionId,
              workspaceId,
              turnId: active.turnId,
              title: update.title ?? "Permission required",
              options: permissionOptions,
            });
            yield* broadcast({
              type: "workspace.status",
              workspaceId,
              status: "needs_approval",
            });
          });

        /**
         * Parses an `elicitation/create` `requestedSchema` into inline fields.
         * Antigravity's `ask_question` sends a flat object schema of string
         * properties, optionally enumerated for choice questions.
         */
        const parseQuestionFields = (params: unknown): QuestionFieldDto[] => {
          const schema = (params as { requestedSchema?: unknown } | undefined)
            ?.requestedSchema as
            | {
                readonly properties?: Record<string, unknown>;
                readonly required?: readonly string[];
              }
            | undefined;
          const properties = schema?.properties ?? {};
          const fields: QuestionFieldDto[] = [];
          for (const [name, rawProperty] of Object.entries(properties)) {
            const property =
              typeof rawProperty === "object" && rawProperty !== null
                ? (rawProperty as {
                    readonly description?: unknown;
                    readonly enum?: readonly unknown[];
                    readonly items?: { readonly enum?: readonly unknown[] };
                    readonly title?: unknown;
                    readonly type?: unknown;
                  })
                : {};
            const label =
              typeof property.title === "string" &&
              property.title.trim().length > 0
                ? property.title
                : name;
            const rawOptions = Array.isArray(property.enum)
              ? property.enum
              : Array.isArray(property.items?.enum)
                ? property.items.enum
                : undefined;
            const options = rawOptions
              ?.filter((option): option is string => typeof option === "string")
              .map((option) => ({ label: option, value: option }));
            fields.push({
              label,
              name,
              type:
                options === undefined || options.length === 0
                  ? "text"
                  : "choice",
              ...(options === undefined ? {} : { options }),
              ...(typeof property.description === "string" &&
              property.description.length > 0
                ? { placeholder: property.description }
                : {}),
            });
          }
          return fields;
        };

        /**
         * Inbound `elicitation/create`: turns the harness's form request into an
         * inline question card and answers it with the user's submitted values.
         * Never auto-approved, even in `full_access`.
         */
        const handleElicitationRequest = (
          workspaceId: string,
          params: unknown
        ): Effect.Effect<unknown> =>
          Effect.gen(function* () {
            const active = activeTurns.get(workspaceId);
            if (active === undefined) {
              return { action: "decline" };
            }
            const message = (params as { message?: unknown } | undefined)
              ?.message;
            const question: PermissionQuestionDto = {
              fields: parseQuestionFields(params),
              message:
                typeof message === "string" && message.trim().length > 0
                  ? message
                  : "The agent needs your input",
            };
            const warning = extractSecurityWarning(params);
            const permissionId = randomUUID();
            const payload: Extract<BlockPayload, { kind: "permission" }> = {
              kind: "permission",
              options: [
                { label: "Submit", optionId: "accept" },
                { label: "Decline", optionId: "decline" },
              ],
              question,
              title: question.message,
              toolCallId: `elicitation:${permissionId}`,
              ...(warning === undefined ? {} : { warning }),
            };
            const deferred = yield* Deferred.make<unknown>();
            pendingPermissions.set(permissionId, {
              claimed: false,
              deferred,
              kind: "elicitation",
              payload,
              turnId: active.turnId,
              workspaceId,
            });
            console.log("[chat-hub] elicitation.request", {
              workspaceId,
              turnId: active.turnId,
              permissionId,
              fields: question.fields.map((field) => field.name),
            });
            yield* broadcast({
              type: "acp.update",
              workspaceId,
              turnId: active.turnId,
              seq: 0,
              blockId: permissionId,
              settled: false,
              payload,
            });
            yield* broadcast({
              type: "permission.request",
              workspaceId,
              turnId: active.turnId,
              permissionId,
              title: question.message,
              options: payload.options,
              question,
              ...(warning === undefined ? {} : { warning }),
            });
            yield* broadcast({
              type: "workspace.status",
              workspaceId,
              status: "needs_approval",
            });
            const reply = yield* Deferred.await(deferred);
            pendingPermissions.delete(permissionId);
            return reply;
          });

        const handleNotification = (
          workspaceId: string,
          method: string,
          params: unknown
        ): Effect.Effect<void> => {
          if (method !== "session/update") {
            return Effect.void;
          }
          const rawUpdate = (params as { update?: AcpUpdateFrame } | undefined)
            ?.update;
          if (rawUpdate === undefined) {
            return Effect.void;
          }
          // Vendor tool frames (`CommandLine`, `Cwd`, `combinedOutput`,
          // `exit_code`) are normalized onto the canonical ACP keys before any
          // block is written, so timelines and diffs stay dialect-agnostic.
          const normalize =
            dialectForWorkspace(workspaceId).normalizeToolUpdate;
          const update: AcpUpdateFrame =
            normalize === undefined ||
            (rawUpdate.sessionUpdate !== "tool_call" &&
              rawUpdate.sessionUpdate !== "tool_call_update")
              ? rawUpdate
              : (normalize(
                  rawUpdate as unknown as Record<string, unknown>
                ) as unknown as AcpUpdateFrame);
          if (reattachingWorkspaces.has(workspaceId)) {
            return Effect.void;
          }
          // Workspace-scoped updates flow outside turns as well (no active
          // turn required), never during `session/load` replay.
          if (update.sessionUpdate === "usage_update") {
            return applyUsage(
              workspaceId,
              timelineFor(workspaceId).handleUsageUpdate(update)
            );
          }
          if (update.sessionUpdate === "config_option_update") {
            return handleConfigOptionUpdate(workspaceId, update);
          }
          // Harness-declared slash commands: cached per workspace (no turn
          // required) so the Context pane can list them on the next read.
          if (update.sessionUpdate === "available_commands_update") {
            commandsByWorkspace.set(
              workspaceId,
              normalizeAvailableCommands(
                update.availableCommands,
                commandsByWorkspace.get(workspaceId) ?? []
              )
            );
            return Effect.void;
          }
          const active = activeTurns.get(workspaceId);
          if (active === undefined) {
            return Effect.void;
          }
          const chunkText =
            update.content && !Array.isArray(update.content)
              ? ((update.content as { text?: string }).text ?? "")
              : "";
          switch (update.sessionUpdate) {
            case "agent_message_chunk": {
              if (active.absorbCompaction) {
                // Raw compaction churn stays out of normal chat bubbles; it
                // settles into the single notice block at turn end.
                return Effect.void;
              }
              return handleChunk(workspaceId, active, "text", chunkText);
            }
            case "agent_thought_chunk": {
              if (active.absorbCompaction) {
                return Effect.void;
              }
              return handleChunk(workspaceId, active, "thinking", chunkText);
            }
            case "tool_call":
            case "tool_call_update": {
              return handleToolCall(workspaceId, active, update);
            }
            case "request_permission": {
              return handlePermissionRequest(workspaceId, active, update);
            }
            default: {
              return Effect.void;
            }
          }
        };

        // Acquiring `socket.reader` performs the WebSocket handshake; it must
        // happen synchronously in the HTTP handler, before it returns a
        // response, or the empty response corrupts the raw socket. Reader,
        // writer, subscription, and the pump fiber all live on the hub scope
        // so they outlive the request and die with the server.
        const registerConnection = (
          socket: Socket,
          readCommand: (chunk: string | Uint8Array) => ClientCommand | undefined
        ): Effect.Effect<
          void,
          SocketError,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* () {
            const reader = yield* socket.reader.pipe(Scope.provide(hubScope));
            const writer = yield* socket.writer.pipe(Scope.provide(hubScope));

            const subscriber: Subscriber = {
              send: (event: ServerEvent) => writer.write(JSON.stringify(event)),
            };
            yield* Effect.gen(function* () {
              yield* Effect.acquireRelease(
                Effect.sync(() => {
                  subscribers.add(subscriber);
                }),
                () =>
                  Effect.sync(() => {
                    subscribers.delete(subscriber);
                  })
              );
              const pump: Effect.Effect<
                void,
                SocketError,
                ChildProcessSpawner.ChildProcessSpawner
              > = Effect.flatMap(reader.pull, (batch) =>
                Effect.forEach(
                  batch,
                  (chunk) =>
                    Effect.gen(function* () {
                      const command = readCommand(chunk);
                      if (command !== undefined) {
                        yield* handleCommand(command);
                      }
                    }),
                  { discard: true }
                ).pipe(Effect.andThen(pump))
              );
              yield* pump.pipe(Effect.forkIn(hubScope));
              // On every connect, surface workspaces whose latest turn ended
              // `interrupted` so clients can offer Resume All.
              yield* emitInterruptedSummary();
            }).pipe(Scope.provide(hubScope));
          });

        const getOrCreateConnection = (
          workspaceId: string
        ): Effect.Effect<
          AcpConnection,
          ChatHubError,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* () {
            const existing = connections.get(workspaceId);
            if (existing !== undefined) {
              return existing.connection;
            }
            const sessionInfo = yield* Effect.orDie(
              historyStore.getWorkspaceSession(workspaceId)
            );
            const permissionMode = permissionModeFor(workspaceId);
            // `--dangerously-skip-permissions` is decided at spawn time only:
            // a later escalation to full access answers requests in-process
            // instead of restarting the harness.
            const launched = harnesses.launch({
              harnessId: harnesses.normalize(
                harnessByWorkspace.get(workspaceId) ?? sessionInfo?.harnessId
              ),
              permissionMode,
            });
            harnessByWorkspace.set(workspaceId, launched.harnessId);
            console.log("[chat-hub] harness.spawn", {
              workspaceId,
              harnessId: launched.harnessId,
              binaryPath: launched.binaryPath,
              skippedPermissions: launched.skippedPermissions,
              args: launched.spec.args,
              ...(launched.unavailableReason === undefined
                ? {}
                : { unavailableReason: launched.unavailableReason }),
            });
            const scope = yield* Scope.make();
            const connection = yield* connect({
              command: harnessCommand(launched.spec),
              cwd: sessionInfo?.cwd,
              savedSessionId: sessionInfo?.harnessSessionId,
              dialect: launched.dialect,
              mcpServers: options.mcpServersFor?.(workspaceId) ?? [],
              onAttachChange: (attaching) => {
                if (attaching) {
                  reattachingWorkspaces.add(workspaceId);
                } else {
                  reattachingWorkspaces.delete(workspaceId);
                }
              },
              onNotification: (notification) =>
                handleNotification(
                  workspaceId,
                  notification.method,
                  notification.params
                ),
              onRequest: (method, params) =>
                Effect.gen(function* () {
                  if (method === "elicitation/create") {
                    return yield* handleElicitationRequest(workspaceId, params);
                  }
                  if (method !== "session/request_permission") {
                    return {};
                  }
                  const active = activeTurns.get(workspaceId);
                  if (active === undefined) {
                    return { outcome: { outcome: "cancelled" } };
                  }
                  const p = params as {
                    toolCall?: {
                      _meta?: Record<string, unknown>;
                      toolCallId?: string;
                      title?: string;
                    };
                    options?: {
                      optionId?: string;
                      name?: string;
                      kind?: string;
                    }[];
                    _meta?: Record<string, unknown>;
                  };
                  const toolCallId = p.toolCall?.toolCallId ?? "";
                  const permissionOptions = (p.options ?? []).map((o) => ({
                    label: o.name ?? o.optionId ?? "Allow",
                    optionId: o.optionId ?? "allow",
                  }));
                  // Full access auto-approves standard permission frames on the
                  // server, but never `interaction_` prompts (standing
                  // `ask_question` questionnaires the model raises).
                  if (
                    permissionModeFor(workspaceId) === "full_access" &&
                    !toolCallId.startsWith("interaction_")
                  ) {
                    const autoOption =
                      permissionOptions.find((o) =>
                        o.optionId.includes("always")
                      ) ??
                      permissionOptions.find((o) =>
                        o.optionId.includes("allow")
                      ) ??
                      permissionOptions[0];
                    console.log("[chat-hub] permission.auto_approved", {
                      workspaceId,
                      toolCallId,
                      optionId: autoOption?.optionId,
                    });
                    return {
                      outcome: {
                        outcome: "selected",
                        optionId: autoOption?.optionId ?? "allow",
                      },
                    };
                  }
                  const knownTool = toolCallId
                    ? active.toolCalls.get(toolCallId)
                    : undefined;
                  const resolvedTitle =
                    p.toolCall?.title && p.toolCall.title.length > 0
                      ? p.toolCall.title
                      : knownTool?.title && knownTool.title.length > 0
                        ? knownTool.title
                        : "Permission requested";
                  const interaction = toolCallId.startsWith("interaction_");
                  const permissionId = randomUUID();
                  const warning = extractSecurityWarning(params);
                  const permissionPayload: Extract<
                    BlockPayload,
                    { kind: "permission" }
                  > = {
                    kind: "permission",
                    toolCallId: toolCallId || permissionId,
                    title: resolvedTitle,
                    options: permissionOptions,
                    ...(warning === undefined ? {} : { warning }),
                    // `interaction_` fallbacks are `ask_question` requests:
                    // render them as an inline card, never auto-approved.
                    ...(interaction
                      ? {
                          question: {
                            fields: [],
                            message: resolvedTitle,
                          } satisfies PermissionQuestionDto,
                        }
                      : {}),
                  };
                  const deferred = yield* Deferred.make<unknown>();
                  pendingPermissions.set(permissionId, {
                    claimed: false,
                    deferred,
                    kind: "request",
                    payload: permissionPayload,
                    turnId: active.turnId,
                    workspaceId,
                  });
                  console.log("[chat-hub] permission.request", {
                    workspaceId,
                    turnId: active.turnId,
                    permissionId,
                    toolCallId: permissionPayload.toolCallId,
                    title: resolvedTitle,
                    options: (p.options ?? []).map((o) => o.optionId),
                  });
                  yield* broadcast({
                    type: "acp.update",
                    workspaceId,
                    turnId: active.turnId,
                    seq: 0,
                    blockId: permissionId,
                    settled: false,
                    payload: permissionPayload,
                  });
                  yield* broadcast({
                    type: "workspace.status",
                    workspaceId,
                    status: "needs_approval",
                  });
                  const reply = yield* Deferred.await(deferred);
                  pendingPermissions.delete(permissionId);
                  return reply;
                }),
            }).pipe(
              Scope.provide(scope),
              Effect.catchTag("AcpConnectionError", (error) =>
                Effect.gen(function* () {
                  yield* Scope.close(scope, Exit.void);
                  connections.delete(workspaceId);
                  return yield* new ChatHubError({ message: error.message });
                })
              )
            );
            connections.set(workspaceId, {
              connection,
              dialect: launched.dialect,
              harnessId: launched.harnessId,
              launchedWithSkipPermissions: launched.skippedPermissions,
            });
            connectionScopes.set(workspaceId, scope);
            return connection;
          });

        /**
         * Kills a workspace's ACP subprocess and forgets its warm state so the
         * next turn spawns a fresh harness. Used when a cancelled
         * `session/prompt` fails to unwind in time or a prompt fails. Also
         * releases the stuck turn's unwind waiters: a recycled harness can
         * never answer its prompt, so awaited turns must stop blocking.
         */
        const recycleConnection = (
          workspaceId: string,
          options?: { readonly preserveTurnId?: string | undefined }
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const stuckTurnId = unwindingByWorkspace.get(workspaceId);
            if (
              stuckTurnId !== undefined &&
              stuckTurnId !== options?.preserveTurnId
            ) {
              unwindingByWorkspace.delete(workspaceId);
              recycledTurns.add(stuckTurnId);
              const stuck = unwinds.get(stuckTurnId);
              if (stuck !== undefined) {
                unwinds.delete(stuckTurnId);
                yield* Deferred.succeed(stuck, "recycled").pipe(Effect.asVoid);
              }
            }
            const scope = connectionScopes.get(workspaceId);
            connectionScopes.delete(workspaceId);
            connections.delete(workspaceId);
            initializedSessions.delete(workspaceId);
            reattachingWorkspaces.delete(workspaceId);
            if (scope !== undefined) {
              yield* Effect.ignore(Scope.close(scope, Exit.void));
            }
            console.log("[chat-hub] connection.recycled", { workspaceId });
          });

        const emitQueueUpdated = (workspaceId: string): Effect.Effect<void> =>
          Effect.gen(function* () {
            const messages = yield* Effect.orDie(
              historyStore.listQueuedMessages(workspaceId)
            );
            yield* broadcast({ type: "queue.updated", workspaceId, messages });
          });

        /**
         * Usage coalescing for one workspace. The `compactionUsageIsStale`
         * hook is per-workspace dialect, not global: a workspace switched to
         * `agy` drops pre-compaction `usage_update` noise while a `vibe-acp`
         * workspace keeps trusting its frames.
         */
        const timelineFor = (workspaceId: string): AcpContextTimeline => {
          const existing = timelines.get(workspaceId);
          if (existing !== undefined) {
            return existing;
          }
          const timeline = new AcpContextTimeline({
            compactionUsageIsStale:
              dialectForWorkspace(workspaceId).compactionUsageIsStale,
          });
          timelines.set(workspaceId, timeline);
          return timeline;
        };

        /** Emits `workspace.usage` when the coalesced usage actually changed. */
        const applyUsage = (
          workspaceId: string,
          usage: AcpContextUsage | null
        ): Effect.Effect<void> =>
          usage === null
            ? Effect.void
            : broadcast(toUsageEvent(workspaceId, usage));

        /** Publishes live `workspace.config` and mirrors it into the cache. */
        const applyConfigOptions = (
          workspaceId: string,
          configOptions: readonly ConfigOptionDto[]
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            configByWorkspace.set(workspaceId, configOptions);
            const harnessId = harnessIdFor(workspaceId);
            yield* broadcast({
              type: "workspace.config",
              workspaceId,
              configOptions,
              harnessId,
              promptSteers: harnesses.dialect(harnessId).promptSteers,
              selected: selectedFromConfigOptions(configOptions),
              overridesProfile: yield* overridesProfileFor(workspaceId),
            });
          });

        /**
         * Server-side permission mode. Escalating to `full_access` answers
         * standard `session/request_permission` frames in-process (no
         * restart); downgrading a `--dangerously-skip-permissions` process
         * recycles only that workspace's subprocess so the next prompt
         * reattaches via `session/resume` (or a SQLite handoff).
         */
        const applyPermissionMode = (
          workspaceId: string,
          mode: PermissionMode
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const previous = permissionModeFor(workspaceId);
            permissionModeByWorkspace.set(workspaceId, mode);
            if (previous === mode) {
              return;
            }
            console.log("[chat-hub] permission_mode", {
              workspaceId,
              from: previous,
              to: mode,
            });
            yield* persistPermissionMode(workspaceId, mode);
            const live = connections.get(workspaceId);
            if (
              live === undefined ||
              !live.launchedWithSkipPermissions ||
              mode === "full_access"
            ) {
              return;
            }
            if (activeTurns.has(workspaceId)) {
              // Never kill a live turn: recycle as soon as it unwinds.
              pendingRecycles.add(workspaceId);
              return;
            }
            yield* recycleConnection(workspaceId);
          });

        /**
         * Persists the model/thinking parts of a selection (mode stays
         * runtime-only). Config ids use the canonical spellings; the store
         * maps `thought_level` aliases as well.
         */
        const persistSelection = (
          workspaceId: string,
          selected: ReturnType<typeof selectedFromConfigOptions>
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            if (selected.modelId !== undefined) {
              yield* Effect.orDie(
                historyStore.setWorkspaceConfigPref({
                  workspaceId,
                  configId: "model",
                  value: selected.modelId,
                })
              );
            }
            if (selected.thinkingLevel !== undefined) {
              yield* Effect.orDie(
                historyStore.setWorkspaceConfigPref({
                  workspaceId,
                  configId: "thinking",
                  value: selected.thinkingLevel,
                })
              );
            }
          });

        /**
         * Subscribe replay: live options when a session is open, otherwise the
         * saved SQLite preferences with an empty option list so the composer
         * can render its graceful placeholder state.
         */
        const emitWorkspaceConfigSnapshot = (
          workspaceId: string
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const live = configByWorkspace.get(workspaceId);
            if (live !== undefined) {
              yield* applyConfigOptions(workspaceId, live);
              return;
            }
            const prefs = yield* Effect.orDie(
              historyStore.getWorkspaceConfig(workspaceId)
            );
            const harnessId = harnessIdFor(workspaceId);
            const cachedOptions = yield* cachedOptionsForHarness(
              historyStore,
              harnessId,
              prefs
            );
            yield* broadcast({
              type: "workspace.config",
              workspaceId,
              configOptions: cachedOptions,
              harnessId,
              promptSteers: harnesses.dialect(harnessId).promptSteers,
              selected: {
                ...(prefs?.modelId != null ? { modelId: prefs.modelId } : {}),
                ...(prefs?.thinkingLevel != null
                  ? { thinkingLevel: prefs.thinkingLevel }
                  : {}),
              },
              overridesProfile: yield* overridesProfileFor(workspaceId),
            });
          });

        const emitUsageSnapshot = (workspaceId: string): Effect.Effect<void> =>
          applyUsage(workspaceId, timelineFor(workspaceId).snapshot());

        /**
         * Publishes the config options of a freshly opened session, applying
         * persisted model/thinking preferences through
         * `session/set_config_option` first so the published selection is the
         * harness-confirmed one. The same pass passively caches the catalog:
         * whichever harness answered `session/new` / `session/load` /
         * `session/resume` defines the Profile role pickers from here on.
         */
        const applySessionConfigOptions = (
          workspaceId: string,
          session: AcpSessionStarted,
          connection: AcpConnection
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            let options = session.configOptions;
            if (options.length === 0) {
              yield* emitWorkspaceConfigSnapshot(workspaceId);
              return;
            }
            const prefs = yield* Effect.orDie(
              historyStore.getWorkspaceConfig(workspaceId)
            );
            if (prefs !== null) {
              for (const target of pendingConfigTargets(options, prefs)) {
                const updated = yield* connection
                  .setConfigOption(target.configId, target.value)
                  .pipe(
                    Effect.catch(() =>
                      Effect.succeed<readonly ConfigOptionDto[]>([])
                    )
                  );
                options =
                  updated.length > 0
                    ? updated
                    : withConfigValue(options, target.configId, target.value);
              }
            }
            yield* Effect.orDie(
              historyStore.setHarnessCatalog({
                configOptions: options,
                harnessId: harnessIdFor(workspaceId),
              })
            );
            yield* applyConfigOptions(workspaceId, options);
          });

        /**
         * Applies one Profile role to a workspace: recycles onto the role's
         * harness when it differs, persists `(harnessId, modelId,
         * thinkingLevel)` so the next `session/new` seeds from them, and — for
         * the same harness with a warm session — pushes `model`/`thinking`
         * live through ACP `session/set_config_option` instead of restarting
         * the subprocess.
         */
        const switchWorkspaceHarnessState = createWorkspaceHarnessSwitcher({
          configByWorkspace,
          harnessByWorkspace,
          harnesses,
          historyStore,
          initializedSessions,
          previousSessionByWorkspace,
          recycleConnection,
          timelines,
        });

        /**
         * Applies one role slot of the active Profile to a workspace. When the
         * harness stays the same and a session is already running, pushes the
         * new model/thinking live through ACP `session/set_config_option`
         * instead of restarting the subprocess.
         */
        const applyRoleConfig = (
          workspaceId: string,
          roleId: ProfileRoleId
        ): Effect.Effect<boolean> =>
          Effect.gen(function* () {
            const config = yield* profileRoleConfig(roleId);
            if (config === null) {
              return false;
            }
            const harnessId = harnesses.normalize(config.harnessId);
            const current = yield* hydrateWorkspaceState(workspaceId);
            const sameHarness = harnessId === current;
            if (!sameHarness) {
              // Cross-harness handoff: tear down ONLY this workspace's
              // subprocess, keep every historical turn's provenance, and let
              // the next `session/new` seed the new harness from SQLite.
              yield* switchWorkspaceHarnessState(workspaceId, harnessId);
            }
            yield* Effect.orDie(
              historyStore.setWorkspaceRoleConfig({
                harnessId,
                modelId: config.modelId,
                thinkingLevel: config.thinkingLevel,
                workspaceId,
              })
            );
            const live = connections.get(workspaceId);
            if (!sameHarness || live === undefined) {
              return true;
            }
            if (!initializedSessions.has(workspaceId)) {
              return true;
            }
            const targets: { configId: string; value: string }[] = [];
            if (config.modelId !== null) {
              targets.push({ configId: "model", value: config.modelId });
            }
            if (config.thinkingLevel !== null) {
              targets.push({
                configId: "thinking",
                value: config.thinkingLevel,
              });
            }
            let options = configByWorkspace.get(workspaceId) ?? [];
            for (const target of targets) {
              const updated = yield* live.connection
                .setConfigOption(target.configId, target.value)
                .pipe(
                  Effect.catch(() =>
                    Effect.succeed<readonly ConfigOptionDto[]>([])
                  )
                );
              options =
                updated.length > 0
                  ? updated
                  : withConfigValue(options, target.configId, target.value);
            }
            if (options.length > 0) {
              yield* applyConfigOptions(workspaceId, options);
            }
            return true;
          });

        /** Harness-driven config change (`config_option_update` notification). */
        const handleConfigOptionUpdate = (
          workspaceId: string,
          update: AcpUpdateFrame
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            let next: readonly ConfigOptionDto[] | null = null;
            if (Array.isArray(update.configOptions)) {
              const refreshed = normalizeConfigOptions(update.configOptions);
              if (refreshed.length > 0) {
                next = refreshed;
              }
            } else if (
              typeof update.configId === "string" &&
              update.configId.length > 0 &&
              typeof update.value === "string" &&
              update.value.length > 0
            ) {
              const current = configByWorkspace.get(workspaceId);
              if (current !== undefined) {
                next = withConfigValue(current, update.configId, update.value);
              }
            }
            if (next === null) {
              return;
            }
            yield* applyConfigOptions(workspaceId, next);
            // Harness-side changes keep the SQLite preferences in sync; echo
            // updates from our own set_config_option calls are idempotent.
            yield* Effect.orDie(
              persistSelection(workspaceId, selectedFromConfigOptions(next))
            );
          });

        /**
         * Settles an `absorbCompaction` (`/compact`) turn into exactly one
         * durable notice block: success info, cancelled warning, or failure
         * error. Raw compaction chunks were suppressed during the turn.
         */
        const writeCompactionNotice = (
          workspaceId: string,
          active: ActiveTurn,
          status: "completed" | "interrupted" | "cancelled" | "error"
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            if (active.compactionNoticeWritten) {
              return;
            }
            active.compactionNoticeWritten = true;
            const payload: BlockPayloadNotice =
              status === "completed"
                ? { kind: "notice", tone: "info", label: "Context compacted" }
                : status === "cancelled"
                  ? {
                      kind: "notice",
                      tone: "warning",
                      label: "Context compaction skipped",
                      detail: "Cancelled before completion",
                    }
                  : {
                      kind: "notice",
                      tone: "error",
                      label: "Context compaction failed",
                      detail: active.compactionError ?? "Turn failed",
                    };
            const written = yield* Effect.orDie(
              historyStore.appendSettledBlock({
                workspaceId,
                turnId: active.turnId,
                kind: "notice",
                payload,
              })
            );
            yield* broadcast({
              type: "acp.update",
              workspaceId,
              turnId: active.turnId,
              seq: written.seq,
              blockId: written.blockId,
              payload,
              settled: true,
            });
          });

        const emitInterruptedSummary = (): Effect.Effect<void> =>
          Effect.gen(function* () {
            const workspaces = yield* Effect.orDie(
              historyStore.listInterruptedWorkspaces()
            );
            if (workspaces.length > 0) {
              console.log(
                "[chat-hub] interrupted.summary",
                workspaces.map((w) => w.workspaceId)
              );
            }
            yield* broadcast({ type: "interrupted.summary", workspaces });
            for (const workspace of workspaces) {
              yield* broadcast({
                type: "workspace.status",
                workspaceId: workspace.workspaceId,
                status: "interrupted",
              });
            }
          });

        /**
         * Promotes an in-flight steered turn to the workspace's active turn
         * once the prompt it was steering finishes. Returns true when a
         * promotion happened, so the caller keeps the workspace streaming.
         */
        const promoteSteeringTurn = (workspaceId: string): boolean => {
          const steeredTurnId = steeringTurns.get(workspaceId);
          const steeredActive = steeringActive.get(workspaceId);
          if (steeredTurnId === undefined || steeredActive === undefined) {
            return false;
          }
          steeringTurns.delete(workspaceId);
          steeringActive.delete(workspaceId);
          activeTurns.set(workspaceId, steeredActive);
          console.log("[chat-hub] steer.promoted", {
            workspaceId,
            turnId: steeredTurnId,
          });
          return true;
        };

        const signalUnwind = (
          workspaceId: string,
          turnId: string
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const unwind = unwinds.get(turnId);
            if (unwind !== undefined) {
              unwinds.delete(turnId);
              recycledTurns.delete(turnId);
              yield* Deferred.succeed(unwind, "unwound").pipe(Effect.asVoid);
            }
            if (unwindingByWorkspace.get(workspaceId) === turnId) {
              unwindingByWorkspace.delete(workspaceId);
            }
          });

        const endTurn = (
          workspaceId: string,
          turnId: string,
          status: "completed" | "interrupted" | "cancelled" | "error"
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* () {
            const active = activeTurns.get(workspaceId);
            if (active !== undefined) {
              for (const open of active.openBlocks.values()) {
                yield* Effect.orDie(historyStore.settleBlock(open.blockId));
              }
              if (active.absorbCompaction) {
                const outcome =
                  status === "completed"
                    ? ("completed" as const)
                    : status === "error"
                      ? ("failed" as const)
                      : ("cancelled" as const);
                yield* applyUsage(
                  workspaceId,
                  timelineFor(workspaceId).endCompaction(outcome)
                );
                yield* writeCompactionNotice(workspaceId, active, status);
              }
            }
            for (const [permId, entry] of pendingPermissions.entries()) {
              if (entry.workspaceId === workspaceId && !entry.claimed) {
                entry.claimed = true;
                pendingPermissions.delete(permId);
                yield* Deferred.succeed(entry.deferred, {
                  outcome: { outcome: "cancelled" },
                });
              }
            }
            yield* Effect.orDie(historyStore.completeTurn(turnId, status));
            const transcript = active?.transcript ?? "";
            const missionStep = active?.missionStep;
            activeTurns.delete(workspaceId);
            console.log("[chat-hub] turn.end", { workspaceId, turnId, status });
            yield* broadcast({
              type: "turn.end",
              workspaceId,
              turnId,
              seq: 0,
              status,
              timestamp: Date.now(),
            });
            // Concurrent steering (`promptSteers`): the steered prompt is
            // still in flight, so it takes over as the live turn instead of
            // the workspace going idle and stranding its stream.
            const promoted = promoteSteeringTurn(workspaceId);
            if (promoted) {
              yield* broadcast({
                type: "workspace.status",
                workspaceId,
                status: "streaming",
              });
              return;
            }
            yield* broadcast({
              type: "workspace.status",
              workspaceId,
              status: "idle",
            });
            // A `full_access` -> restricted downgrade waited for this turn to
            // unwind before recycling the `--dangerously-skip-permissions`
            // subprocess.
            if (pendingRecycles.delete(workspaceId)) {
              yield* recycleConnection(workspaceId);
            }
            if (pendingProfileSync.delete(workspaceId)) {
              yield* settings.syncWorkspaceToActiveProfile(workspaceId);
            }
            if (status !== "completed") {
              if (pendingReviews.delete(workspaceId)) {
                yield* Effect.orDie(
                  historyStore.updateMissionRow({
                    phase: "build",
                    workspaceId,
                  })
                );
              }
              return;
            }
            if (pendingReviews.delete(workspaceId)) {
              const row = yield* Effect.orDie(
                historyStore.getWorkspaceRow(workspaceId)
              );
              const project =
                row === null
                  ? null
                  : yield* Effect.orDie(
                      historyStore.getProjectById(row.projectId)
                    );
              if (row !== null && project !== null) {
                yield* Effect.ignore(launchReviewTurn(row, project));
                return;
              }
            }
            // A Mission review turn owns what happens next: advance to
            // In Review, or loop the findings back into a build turn.
            if (missionStep === "review") {
              yield* finishReviewTurn(workspaceId, transcript);
              return;
            }
            // Auto-drain: the next queued follow-up becomes the next turn.
            // Cancelled / interrupted / errored turns leave the queue paused.
            const head = yield* Effect.orDie(
              historyStore.takeQueuedMessage(workspaceId)
            );
            if (head === null) {
              return;
            }
            yield* emitQueueUpdated(workspaceId);
            yield* Effect.forkIn(hubScope)(startTurn(workspaceId, head.text));
          });

        const emitDeferredSwitchNotice = (
          workspaceId: string,
          targetTurnId: string,
          harnessId: string
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const divider = yield* Effect.orDie(
              historyStore.recordHarnessSwitchNoticeBeforeTurn({
                workspaceId,
                targetTurnId,
                toHarnessId: harnessId,
                labelForHarness: (id) => harnesses.descriptor(id).label,
              })
            );
            if (divider === null) {
              return;
            }
            console.log("[chat-hub] harness.switched", {
              workspaceId,
              from: divider.fromHarnessId,
              to: harnessId,
              turnId: divider.turnId,
              beforeTurnId: targetTurnId,
            });
            yield* broadcast({
              type: "acp.update",
              workspaceId,
              turnId: divider.turnId,
              beforeTurnId: targetTurnId,
              seq: divider.seq,
              blockId: divider.blockId,
              settled: true,
              payload: divider.payload,
            });
          });

        /**
         * One prompt attempt on the workspace's live harness. Standing
         * instructions (the SQLite handoff) are handed to `ensureSession`, so
         * the dialect decides delivery: `_meta.antigravity.systemPrompt.append`
         * on `session/new` (`agy`) or a first-turn prompt prefix (`vibe-acp`).
         */
        const attemptTurn = (
          workspaceId: string,
          turnId: string,
          text: string,
          turnOptions?: { readonly suppressHandoff?: boolean | undefined }
        ): Effect.Effect<
          { readonly stopReason: string },
          ChatHubError | AcpConnectionError,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* () {
            // A prior turn may still be setting up or unwinding its
            // `session/prompt` on this harness (cancel + immediate re-send):
            // wait for it, recycling the connection when it misses the
            // timeout, so two prompts never interleave on one subprocess.
            const priorTurnId = unwindingByWorkspace.get(workspaceId);
            if (priorTurnId !== undefined && priorTurnId !== turnId) {
              const unwound = yield* awaitUnwindTurn(priorTurnId);
              if (!unwound) {
                yield* recycleConnection(workspaceId);
              }
            }
            // Claim the workspace's single prompt slot *before* the session
            // handshake, so a turn cancelled mid-handshake still blocks (and
            // eventually recycles) the replacement prompt.
            unwindingByWorkspace.set(workspaceId, turnId);
            const harnessId = yield* hydrateWorkspaceState(workspaceId);
            const connection = yield* getOrCreateConnection(workspaceId);
            const alreadyOpened = initializedSessions.has(workspaceId);
            // A fresh session needs the compact SQLite handoff; review turns
            // opt out so the reviewer starts with zero history.
            const handoff =
              alreadyOpened || turnOptions?.suppressHandoff === true
                ? null
                : yield* Effect.orDie(
                    historyStore.buildHandoffSummary(workspaceId, turnId)
                  );
            const session = yield* connection.ensureSession({
              ...(handoff === null ? {} : { instructions: handoff }),
            });
            yield* Effect.orDie(
              historyStore.setTurnHarnessSession({
                turnId,
                harnessId,
                harnessSessionId: session.sessionId,
              })
            );

            const activeTurn = activeTurns.get(workspaceId);
            if (activeTurn !== undefined && activeTurn.absorbCompaction) {
              // From here on, compaction-time `usage_update` frames are
              // suspect (dropped entirely when the dialect marks them stale).
              timelineFor(workspaceId).beginCompaction();
            }

            if (!alreadyOpened) {
              initializedSessions.add(workspaceId);
              previousSessionByWorkspace.delete(workspaceId);
              yield* Effect.orDie(
                historyStore.setWorkspaceSession({
                  workspaceId,
                  harnessId,
                  harnessSessionId: session.sessionId,
                })
              );
              yield* emitDeferredSwitchNotice(workspaceId, turnId, harnessId);
              // Publish live configOptions, applying persisted preferences
              // via `session/set_config_option` before the prompt runs.
              yield* applySessionConfigOptions(
                workspaceId,
                session,
                connection
              );
              console.log("[chat-hub] session.opened", {
                workspaceId,
                harnessId,
                kind: session.kind,
                sessionId: session.sessionId,
                cwd: session.cwd,
                replacedPreviousSession:
                  session.kind === "new"
                    ? session.replacedPreviousSession
                    : false,
                ...(session.kind === "new" && session.restoreError
                  ? { restoreError: session.restoreError }
                  : {}),
              });
              if (handoff !== null) {
                console.log("[chat-hub] handoff_injected", {
                  workspaceId,
                  turnId,
                  harnessId,
                  delivery: harnesses.dialect(harnessId).instructionsDelivery,
                  handoffLength: handoff.length,
                });
              }
            }

            if (unwinds.get(turnId) === undefined) {
              // Turn settled (or its connection was recycled) before the
              // prompt even started.
              return yield* new ChatHubError({
                message: "turn settled before prompt started",
              });
            }
            unwindingByWorkspace.set(workspaceId, turnId);
            return yield* connection.prompt(text);
          });

        const runTurn = (
          workspaceId: string,
          turnId: string,
          text: string,
          turnOptions?: { readonly suppressHandoff?: boolean | undefined }
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.matchEffect(
            attemptTurn(workspaceId, turnId, text, turnOptions).pipe(
              // A lost or poisoned `agy` session (`Session not found`,
              // `MODEL_PLACEHOLDER_*`, `Corrupted thought signature`) is
              // recovered once by replacing the subprocess and the stored
              // session id, then replaying the turn against a fresh handoff.
              Effect.catchIf(
                (error) =>
                  error._tag === "AcpConnectionError" &&
                  isRecoverableSessionLoss(
                    dialectForWorkspace(workspaceId),
                    error.message
                  ),
                () =>
                  Effect.gen(function* () {
                    console.warn("[chat-hub] session.lost", {
                      workspaceId,
                      turnId,
                    });
                    yield* recycleConnection(workspaceId, {
                      preserveTurnId: turnId,
                    });
                    yield* Effect.orDie(
                      historyStore.setWorkspaceSession({
                        workspaceId,
                        harnessId: harnessIdFor(workspaceId),
                        harnessSessionId: null,
                      })
                    );
                    return yield* attemptTurn(
                      workspaceId,
                      turnId,
                      text,
                      turnOptions
                    );
                  })
              )
            ),
            {
              onFailure: (error: ChatHubError | AcpConnectionError) =>
                Effect.gen(function* () {
                  yield* signalUnwind(workspaceId, turnId);
                  // `agy` answers an unauthenticated `initialize`/prompt with
                  // `-32000 Authentication required`; the user needs the
                  // actionable `agy --login` instruction, not the raw code.
                  const mapped = mapHarnessError(
                    dialectForWorkspace(workspaceId),
                    {
                      message: error.message,
                      ...(error._tag === "AcpConnectionError" &&
                      error.code !== undefined
                        ? { code: error.code }
                        : {}),
                    }
                  );
                  console.error("[chat-hub] runTurn failed", {
                    workspaceId,
                    turnId,
                    error: error.message,
                    signInRequired: mapped.signInRequired,
                  });
                  const stillActive = activeTurns.get(workspaceId);
                  if (
                    stillActive !== undefined &&
                    stillActive.turnId === turnId
                  ) {
                    if (
                      stillActive.absorbCompaction &&
                      stillActive.compactionError === undefined
                    ) {
                      stillActive.compactionError = mapped.message;
                    }
                    yield* broadcast({
                      type: "server.error",
                      workspaceId,
                      message: mapped.message,
                    });
                    yield* endTurn(workspaceId, turnId, "error");
                  }
                  // The connection is in an unknown state after a failed
                  // prompt: drop it so the next turn spawns a fresh harness.
                  yield* recycleConnection(workspaceId);
                }),
              onSuccess: (result) =>
                Effect.gen(function* () {
                  yield* signalUnwind(workspaceId, turnId);
                  const stillActive = activeTurns.get(workspaceId);
                  if (
                    stillActive === undefined ||
                    stillActive.turnId !== turnId
                  ) {
                    // Cancelled before the harness unwound: turn already
                    // recorded as cancelled, never overwritten to completed.
                    return;
                  }
                  yield* endTurn(
                    workspaceId,
                    turnId,
                    result.stopReason === "cancelled"
                      ? "cancelled"
                      : "completed"
                  );
                }),
            }
          );

        const startTurn = (
          workspaceId: string,
          text: string,
          turnOptions?: {
            readonly missionStep?: "review" | undefined;
            /** Mission lifecycle turns must not inherit build conversation. */
            readonly suppressHandoff?: boolean | undefined;
          }
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* () {
            if (activeTurns.has(workspaceId)) {
              yield* broadcast({
                type: "server.error",
                workspaceId,
                message: "workspace already has an active turn",
              });
              return;
            }
            const created = yield* Effect.orDie(
              historyStore.createTurn(workspaceId, text)
            );
            // Register the unwind signal before the turn becomes visible so a
            // cancel racing the prompt start still gets a watchdog target.
            const unwind = yield* Deferred.make<"unwound" | "recycled">();
            unwinds.set(created.turnId, unwind);
            console.log("[chat-hub] chat.send", {
              workspaceId,
              turnId: created.turnId,
              seq: created.turnSeq,
            });
            activeTurns.set(workspaceId, {
              turnId: created.turnId,
              transcript: "",
              ...(turnOptions?.missionStep === undefined
                ? {}
                : { missionStep: turnOptions.missionStep }),
              cancelRequested: false,
              absorbCompaction: isCompactionRequest(text),
              compactionNoticeWritten: false,
              openBlocks: new Map(),
              toolCalls: new Map(),
            });
            yield* broadcast({
              type: "turn.ack",
              workspaceId,
              turnId: created.turnId,
              seq: created.turnSeq,
              userBlockId: created.userBlockId,
              timestamp: created.createdAt,
              userText: text,
            });
            yield* broadcast({
              type: "workspace.status",
              workspaceId,
              status: "streaming",
            });
            yield* Effect.forkIn(hubScope)(
              runTurn(workspaceId, created.turnId, text, turnOptions)
            );
          });

        /**
         * Settles one steered turn. A steered turn that was already promoted
         * is the live turn and settles through `endTurn`; one that is still
         * secondary finishes on its own while the original prompt streams.
         */
        const settleSteeringTurn = (
          workspaceId: string,
          turnId: string,
          status: "completed" | "cancelled" | "error",
          message?: string
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* () {
            if (activeTurns.get(workspaceId)?.turnId === turnId) {
              if (message !== undefined) {
                yield* broadcast({
                  type: "server.error",
                  workspaceId,
                  message,
                });
              }
              yield* endTurn(workspaceId, turnId, status);
              return;
            }
            if (steeringTurns.get(workspaceId) === turnId) {
              steeringTurns.delete(workspaceId);
              steeringActive.delete(workspaceId);
            }
            yield* Effect.orDie(historyStore.completeTurn(turnId, status));
            if (message !== undefined) {
              yield* broadcast({ type: "server.error", workspaceId, message });
            }
            yield* broadcast({
              type: "turn.end",
              workspaceId,
              turnId,
              seq: 0,
              status,
              timestamp: Date.now(),
            });
            console.log("[chat-hub] steer.end", {
              workspaceId,
              turnId,
              status,
            });
            // The prompt it steered is still running: keep the workspace
            // streaming rather than flashing idle.
            yield* broadcast({
              type: "workspace.status",
              workspaceId,
              status: activeTurns.has(workspaceId) ? "streaming" : "idle",
            });
          });

        /**
         * `promptSteers` steering: dispatch a concurrent `session/prompt` on
         * the live harness (max two in flight: active + steering) instead of
         * `cancelForSteer`. A third message falls back to the durable queue.
         */
        const startSteeringTurn = (
          workspaceId: string,
          text: string
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* () {
            if (steeringTurns.has(workspaceId)) {
              yield* Effect.orDie(
                historyStore.enqueueQueuedMessage({ workspaceId, text })
              );
              yield* emitQueueUpdated(workspaceId);
              return;
            }
            const created = yield* Effect.orDie(
              historyStore.createTurn(workspaceId, text)
            );
            steeringTurns.set(workspaceId, created.turnId);
            steeringActive.set(workspaceId, {
              absorbCompaction: isCompactionRequest(text),
              cancelRequested: false,
              compactionNoticeWritten: false,
              openBlocks: new Map(),
              toolCalls: new Map(),
              transcript: "",
              turnId: created.turnId,
            });
            yield* broadcast({
              type: "turn.ack",
              workspaceId,
              turnId: created.turnId,
              seq: created.turnSeq,
              userBlockId: created.userBlockId,
              timestamp: created.createdAt,
              userText: text,
            });
            console.log("[chat-hub] chat.steer.concurrent", {
              workspaceId,
              turnId: created.turnId,
            });
            yield* Effect.forkIn(hubScope)(
              Effect.matchEffect(
                Effect.gen(function* () {
                  const connection = yield* getOrCreateConnection(workspaceId);
                  const session = yield* connection.ensureSession();
                  yield* Effect.orDie(
                    historyStore.setTurnHarnessSession({
                      turnId: created.turnId,
                      harnessId: harnessIdFor(workspaceId),
                      harnessSessionId: session.sessionId,
                    })
                  );
                  return yield* connection.prompt(text);
                }),
                {
                  onFailure: (error: ChatHubError | AcpConnectionError) =>
                    settleSteeringTurn(
                      workspaceId,
                      created.turnId,
                      "error",
                      mapHarnessError(dialectForWorkspace(workspaceId), {
                        message: error.message,
                        ...(error._tag === "AcpConnectionError" &&
                        error.code !== undefined
                          ? { code: error.code }
                          : {}),
                      }).message
                    ),
                  onSuccess: (result) =>
                    settleSteeringTurn(
                      workspaceId,
                      created.turnId,
                      result.stopReason === "cancelled"
                        ? "cancelled"
                        : "completed"
                    ),
                }
              )
            );
          });

        /**
         * Raced against the unwind deferred of a specific turn: resolves
         * `true` when that turn's prompt unwound in time, `false` once the
         * timeout elapsed. Watching by turnId keeps a stale watchdog from
         * resolving against a replacement turn's unwind.
         */
        const awaitUnwindTurn = (turnId: string): Effect.Effect<boolean> =>
          Effect.gen(function* () {
            const unwind = unwinds.get(turnId);
            if (unwind === undefined) {
              // A recycled turn never unwound gracefully: report it so the
              // caller recycles (idempotently) before prompting again.
              return !recycledTurns.delete(turnId);
            }
            return yield* Effect.race(
              Effect.map(
                Deferred.await(unwind),
                (verdict) => verdict === "unwound"
              ),
              Effect.as(
                Effect.sleep(Duration.millis(cancelUnwindTimeoutMs)),
                false
              )
            );
          });

        /**
         * Graceful cancel: notify the agent (`session/cancel` notification,
         * subprocess stays alive), settle the turn as `cancelled`, and fork a
         * watchdog that recycles the harness if `session/prompt` never
         * unwinds. Returns the cancelled turn's id, or null when the
         * workspace had no cancellable turn.
         */
        const requestCancel = (
          workspaceId: string
        ): Effect.Effect<
          string | null,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* () {
            const active = activeTurns.get(workspaceId);
            if (active === undefined || active.cancelRequested) {
              return null;
            }
            active.cancelRequested = true;
            const live = connections.get(workspaceId);
            if (live !== undefined) {
              yield* Effect.ignore(live.connection.cancel());
            }
            console.log("[chat-hub] chat.cancel", {
              workspaceId,
              turnId: active.turnId,
            });
            yield* endTurn(workspaceId, active.turnId, "cancelled");
            // The watchdog watches only this turn's unwind, so a replacement
            // turn's prompt can never be cut short by it.
            yield* Effect.forkIn(hubScope)(
              Effect.gen(function* () {
                const unwound = yield* awaitUnwindTurn(active.turnId);
                if (!unwound) {
                  yield* recycleConnection(workspaceId);
                }
              })
            );
            return active.turnId;
          });

        // -----------------------------------------------------------------
        // Mission lifecycle: Plan delegates over authenticated `/mcp`, the
        // Approve to Build gate pauses before building, review runs in a
        // fresh zero-history session, and merge/archive stay deterministic.
        // -----------------------------------------------------------------

        /** Re-provides the spawner so mission helpers stay env-free. */
        const withSpawner = <A, E>(
          effect: Effect.Effect<A, E, ChildProcessSpawner.ChildProcessSpawner>
        ): Effect.Effect<A, E> =>
          effect.pipe(
            Effect.provideService(
              ChildProcessSpawner.ChildProcessSpawner,
              spawner
            )
          );

        const broadcastProjectsChanged = (
          projectId: string,
          reason: MissionChangeReason,
          workspaceId?: string
        ): Effect.Effect<void> =>
          broadcast({
            type: "projects.changed",
            projectId,
            reason,
            ...(workspaceId === undefined ? {} : { workspaceId }),
          });

        const requireWorkspaceRow = (
          workspaceId: string
        ): Effect.Effect<WorkspaceRowDto, MissionError> =>
          Effect.gen(function* () {
            const row = yield* Effect.orDie(
              historyStore.getWorkspaceRow(workspaceId)
            );
            if (row === null) {
              return yield* missionError(
                "unknown_workspace",
                `unknown workspace: ${workspaceId}`
              );
            }
            return row;
          });

        const requireProject = (
          row: WorkspaceRowDto
        ): Effect.Effect<ProjectRow, MissionError> =>
          Effect.gen(function* () {
            const project = yield* Effect.orDie(
              historyStore.getProjectById(row.projectId)
            );
            if (project === null) {
              return yield* missionError(
                "unknown_workspace",
                `unknown project: ${row.projectId}`
              );
            }
            return project;
          });

        const requireMission = (
          workspaceId: string
        ): Effect.Effect<WorkspaceRowDto, MissionError> =>
          Effect.gen(function* () {
            const row = yield* requireWorkspaceRow(workspaceId);
            if (row.kind !== "mission") {
              return yield* missionError(
                "wrong_workspace_kind",
                `${workspaceId} is not a Mission`
              );
            }
            if (row.status === "archived") {
              return yield* missionError(
                "mission_archived",
                `${workspaceId} is archived`
              );
            }
            return row;
          });

        /** Prompt framing for one Mission row (never null for missions). */
        const missionPromptContext = (
          row: WorkspaceRowDto,
          baseBranch: string
        ): MissionPromptContext => ({
          baseBranch,
          branchName: row.branch,
          goal: row.goal ?? row.name,
          name: row.name,
          specSummary: row.specSummary,
          worktreePath: row.worktreePath,
        });

        const applyMissionUpdate = (
          input: Parameters<typeof historyStore.updateMissionRow>[0]
        ): Effect.Effect<WorkspaceRowDto, MissionError> =>
          Effect.gen(function* () {
            const updated = yield* Effect.orDie(
              historyStore.updateMissionRow(input)
            );
            if (updated === null) {
              return yield* missionError(
                "unknown_mission",
                `unknown mission: ${input.workspaceId}`
              );
            }
            return updated;
          });

        const startMissionTurn = (
          workspaceId: string,
          prompt: string
        ): Effect.Effect<void> =>
          Effect.forkIn(hubScope)(
            withSpawner(startTurn(workspaceId, prompt))
          ).pipe(Effect.asVoid);

        /** Branch name for a Mission rename request, normalized to `sakti/*`. */
        const toMissionBranch = (candidate: string): string => {
          const trimmed = candidate.trim();
          const withoutPrefix = trimmed.startsWith("sakti/")
            ? trimmed.slice("sakti/".length)
            : trimmed;
          const slug = withoutPrefix
            .toLowerCase()
            .replace(/[^a-z0-9]+/gu, "-")
            .replace(/^-+|-+$/gu, "")
            .slice(0, 48);
          return `sakti/${slug.length > 0 ? slug : "mission"}`;
        };

        const missionWorkspaceId = (
          projectId: string,
          slug: string,
          rows: readonly WorkspaceRowDto[]
        ): string => {
          const base = `${projectId}:${slug}`;
          let candidate = base;
          let suffix = 1;
          while (rows.some((row) => row.id === candidate)) {
            suffix += 1;
            candidate = `${base}-${suffix}`;
          }
          return candidate;
        };

        /**
         * Plan → Mission: validates git HEAD, allocates a managed worktree,
         * persists the Mission (`todo`/`specify`), then immediately starts the
         * `specify` turn in parallel so delegation is not serialized.
         */
        const createMission = (
          planWorkspaceId: string,
          input: CreateMissionInput
        ): Effect.Effect<WorkspaceRowDto, MissionError> =>
          Effect.gen(function* () {
            const plan = yield* requireWorkspaceRow(planWorkspaceId);
            if (plan.kind !== "plan") {
              return yield* missionError(
                "wrong_workspace_kind",
                "create_mission is only available to a Plan workspace"
              );
            }
            const project = yield* requireProject(plan);
            const rows = yield* Effect.orDie(
              historyStore.listProjectWorkspaces(project.id)
            );
            const missions = rows.filter((row) => row.kind === "mission");
            const created = createMissionWorktree({
              baseBranch: project.defaultBranch,
              missionName: input.name,
              projectId: project.id,
              projectRootPath: project.rootPath,
              takenBranches: missions
                .map((row) => row.branch)
                .filter((branch): branch is string => branch !== null),
              takenSlugs: missions.map((row) =>
                row.id.split(":").slice(1).join(":")
              ),
              worktreesRoot: options.worktreesRoot,
            });
            if (!created.ok) {
              const code =
                created.reason === "not_git_repo" ||
                created.reason === "no_head"
                  ? "not_a_git_repository"
                  : "worktree_creation_failed";
              return yield* missionError(code, created.message);
            }

            const workspaceId = missionWorkspaceId(
              project.id,
              created.slug,
              rows
            );
            // Precedence: an explicit `create_mission({ harnessId })` pins the
            // harness (and marks the Mission as overriding), otherwise the
            // active Profile's `specify` role decides harness/model/thinking.
            const pinned = input.harnessId !== undefined;
            const roleConfig = pinned
              ? null
              : yield* profileRoleConfig("specify");
            const harnessId = harnesses.normalize(
              input.harnessId ?? roleConfig?.harnessId ?? null
            );
            const createInput: MissionRowCreate = {
              baseBranch: created.baseBranch,
              branch: created.branch,
              goal: input.goal,
              harnessId,
              modelId: roleConfig?.modelId ?? null,
              name: input.name,
              overridesProfile: pinned,
              phase: "specify",
              projectId: project.id,
              status: "todo",
              thinkingLevel: roleConfig?.thinkingLevel ?? null,
              workspaceId,
              worktreePath: created.worktreePath,
            };
            const row = yield* Effect.orDie(
              historyStore.createMissionRow(createInput)
            );
            harnessByWorkspace.set(workspaceId, harnessId);
            overridesProfileByWorkspace.set(workspaceId, pinned);
            yield* broadcastProjectsChanged(
              project.id,
              "mission_created",
              workspaceId
            );
            yield* startMissionTurn(
              workspaceId,
              buildSpecifyPrompt(missionPromptContext(row, created.baseBranch))
            );
            return row;
          });

        /** Fresh, zero-history review session: only spec + diff + worktree. */
        const launchReviewTurn = (
          row: WorkspaceRowDto,
          project: ProjectRow
        ): Effect.Effect<void, MissionError> =>
          Effect.gen(function* () {
            const baseBranch =
              row.baseBranch ?? project.defaultBranch ?? "main";
            const diff =
              row.worktreePath === null
                ? ""
                : readRangeDiff(row.worktreePath, baseBranch, "HEAD");
            const prompt = buildReviewPrompt({
              diff,
              maxRounds: MAX_REVIEW_ROUNDS,
              round: row.reviewRound + 1,
              specSummary: row.specSummary,
              worktreePath: row.worktreePath,
            });
            // The Adversarial Review session follows the active Profile's
            // `review` role unless this workspace pinned its own settings.
            if (!(yield* overridesProfileFor(row.id))) {
              yield* applyRoleConfig(row.id, "review");
            }
            // Drop the warm build subprocess and its stored session so the
            // reviewer cannot inherit the builder's assumptions.
            yield* recycleConnection(row.id);
            yield* Effect.orDie(
              historyStore.setWorkspaceSession({
                harnessId: harnessIdFor(row.id),
                harnessSessionId: null,
                workspaceId: row.id,
              })
            );
            yield* Effect.forkIn(hubScope)(
              withSpawner(
                startTurn(row.id, prompt, {
                  missionStep: "review",
                  suppressHandoff: true,
                })
              )
            ).pipe(Effect.asVoid);
          });

        /**
         * Mission → build (`specSummary`) or → review. `build` only records the
         * spec and opens the Approve to Build gate; `review` starts the fresh
         * adversarial session immediately.
         */
        const transitionMission = (
          workspaceId: string,
          input: TransitionMissionInput
        ): Effect.Effect<WorkspaceRowDto, MissionError> =>
          Effect.gen(function* () {
            const row = yield* requireMission(workspaceId);
            if (row.status === "done") {
              return yield* missionError(
                "invalid_transition",
                "this Mission is already done"
              );
            }
            const project = yield* requireProject(row);

            if (input.to === "build") {
              if (row.phase !== "specify") {
                return yield* missionError(
                  "invalid_transition",
                  `Mission is already in ${row.phase}`
                );
              }
              if (row.pendingApproval !== null) {
                return yield* missionError(
                  "invalid_transition",
                  "Mission is already awaiting Approve to Build"
                );
              }
              const specSummary =
                input.specSummary?.trim() ??
                (row.specSummary === null ? "" : row.specSummary);
              if (specSummary.length === 0) {
                return yield* missionError(
                  "invalid_input",
                  'transition_mission({ to: "build" }) requires specSummary'
                );
              }
              let branch = row.branch;
              if (input.branchName !== undefined) {
                const next = toMissionBranch(input.branchName);
                const renamed = renameMissionBranch({
                  from: row.branch,
                  to: next,
                  worktreePath: row.worktreePath ?? project.rootPath,
                });
                if (!renamed.ok) {
                  return yield* missionError(
                    "worktree_creation_failed",
                    renamed.message ?? "branch rename failed"
                  );
                }
                branch = next;
              }
              const approval: MissionApprovalDto = {
                branchName: branch,
                kind: "approve_build",
                requestedAt: new Date().toISOString(),
                specSummary,
              };
              const updated = yield* applyMissionUpdate({
                branch,
                pendingApproval: approval,
                specSummary,
                workspaceId,
              });
              yield* broadcastProjectsChanged(
                updated.projectId,
                "mission_updated",
                workspaceId
              );
              return updated;
            }

            if (row.phase !== "build") {
              return yield* missionError(
                "invalid_transition",
                `transition_mission({ to: "review" }) requires the build phase (currently ${row.phase})`
              );
            }
            const reviewing = yield* applyMissionUpdate({
              phase: "review",
              workspaceId,
            });
            yield* broadcastProjectsChanged(
              reviewing.projectId,
              "mission_updated",
              workspaceId
            );
            if (activeTurns.has(workspaceId)) {
              pendingReviews.add(workspaceId);
            } else {
              yield* launchReviewTurn(reviewing, project);
            }
            return reviewing;
          });

        /**
         * Runs after a review turn settles: a clean pass advances to
         * **In Review**, findings loop back into `build` (bounded to
         * `MAX_REVIEW_ROUNDS`), and a capped Mission is handed to the user.
         */
        const finishReviewTurn = (
          workspaceId: string,
          transcript: string
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const row = yield* Effect.orDie(
              historyStore.getWorkspaceRow(workspaceId)
            );
            if (row === null || row.kind !== "mission") {
              return;
            }
            const project = yield* Effect.orDie(
              historyStore.getProjectById(row.projectId)
            );
            const baseBranch =
              row.baseBranch ?? project?.defaultBranch ?? "main";
            const round = row.reviewRound + 1;
            const verdict = parseReviewVerdict(transcript);
            const findings = extractReviewFindings(transcript);
            console.log("[chat-hub] mission.review", {
              verdict,
              round,
              workspaceId,
            });

            if (verdict === "pass" || round >= MAX_REVIEW_ROUNDS) {
              const updated = yield* Effect.orDie(
                historyStore.updateMissionRow({
                  pendingApproval: null,
                  phase: "review",
                  reviewRound: round,
                  status: "in_review",
                  workspaceId,
                })
              );
              yield* broadcastProjectsChanged(
                row.projectId,
                "mission_updated",
                workspaceId
              );
              yield* broadcast({
                type: "workspace.status",
                workspaceId,
                status: "idle",
              });
              if (updated === null) {
                return;
              }
              return;
            }

            const updated = yield* Effect.orDie(
              historyStore.updateMissionRow({
                phase: "build",
                reviewRound: round,
                workspaceId,
              })
            );
            yield* broadcastProjectsChanged(
              row.projectId,
              "mission_updated",
              workspaceId
            );
            if (updated === null) {
              return;
            }
            yield* startMissionTurn(
              workspaceId,
              buildBuildPrompt(
                missionPromptContext(updated, baseBranch),
                findings
              )
            );
          });

        /** Approve to Build: clears the gate and launches the build turn. */
        const approveBuild = (
          workspaceId: string
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* () {
            const row = yield* requireMission(workspaceId);
            const approval = row.pendingApproval;
            if (approval === null) {
              return yield* missionError(
                "invalid_transition",
                "this Mission is not waiting for Approve to Build"
              );
            }
            const project = yield* requireProject(row);
            const updated = yield* applyMissionUpdate({
              pendingApproval: null,
              phase: "build",
              specSummary: approval.specSummary,
              status: "in_progress",
              workspaceId,
            });
            yield* broadcastProjectsChanged(
              updated.projectId,
              "mission_updated",
              workspaceId
            );
            // Approve to Build (specify → build): a workspace that has not
            // pinned its own settings follows the active Profile's `build`
            // role — live via `session/set_config_option` on the same harness,
            // or a clean subprocess handoff onto a different harness seeded
            // from `specSummary` + the SQLite build handoff.
            if (!(yield* overridesProfileFor(workspaceId))) {
              yield* applyRoleConfig(workspaceId, "build");
            }
            const baseBranch =
              updated.baseBranch ?? project.defaultBranch ?? "main";
            yield* startMissionTurn(
              workspaceId,
              buildBuildPrompt(missionPromptContext(updated, baseBranch))
            );
            return { mission: updated };
          });

        /**
         * In Review → Done. A clean `git merge --no-ff` removes the worktree;
         * a conflict leaves `main` pristine (`merge --abort` already ran),
         * keeps the Mission `in_review`, and starts one recovery turn inside
         * the worktree before the user retries.
         */
        const completeMerge = (
          workspaceId: string
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* () {
            const row = yield* requireMission(workspaceId);
            if (row.status !== "in_review") {
              return yield* missionError(
                "invalid_transition",
                "only an In Review Mission can be merged"
              );
            }
            if (row.branch === null) {
              return yield* missionError(
                "merge_failed",
                "this Mission has no branch to merge"
              );
            }
            const project = yield* requireProject(row);
            const merged = mergeMissionBranch({
              branch: row.branch,
              projectRootPath: project.rootPath,
            });

            if (merged.ok) {
              if (row.worktreePath !== null) {
                archiveMissionWorktree({
                  projectRootPath: project.rootPath,
                  worktreePath: row.worktreePath,
                });
              }
              yield* scriptRunner.killWorkspace(workspaceId);
              const updated = yield* applyMissionUpdate({
                pendingApproval: null,
                phase: "done",
                status: "done",
                worktreePath: null,
                workspaceId,
              });
              yield* broadcastProjectsChanged(
                updated.projectId,
                "mission_merged",
                workspaceId
              );
              return { mission: updated };
            }

            const conflict: MissionConflictDto = {
              conflicts: merged.conflicts,
              message: merged.message,
            };
            // `main` is pristine again; stay in review so the retry is safe.
            const updated = yield* applyMissionUpdate({
              phase: "review",
              status: "in_review",
              workspaceId,
            });
            yield* broadcastProjectsChanged(
              updated.projectId,
              "mission_updated",
              workspaceId
            );
            yield* broadcast({
              message: conflict.message,
              type: "server.error",
              workspaceId,
            });
            if (row.worktreePath !== null) {
              yield* startMissionTurn(
                workspaceId,
                buildConflictRecoveryPrompt({
                  baseBranch: row.baseBranch ?? project.defaultBranch ?? "main",
                  branchName: row.branch,
                  conflicts: conflict.conflicts,
                  worktreePath: row.worktreePath,
                })
              );
            }
            return { conflict, mission: updated };
          });

        /** Mark Done without merging (external-PR workflow); keeps worktree. */
        const markDone = (
          workspaceId: string
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* () {
            const row = yield* requireMission(workspaceId);
            const updated = yield* applyMissionUpdate({
              pendingApproval: null,
              phase: "done",
              status: "done",
              workspaceId,
            });
            yield* broadcastProjectsChanged(
              updated.projectId,
              "mission_updated",
              workspaceId
            );
            return { mission: updated };
          });

        /** Archive: frees worktree disk, keeps branch ref + transcript. */
        const archiveMission = (
          workspaceId: string
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* () {
            const row = yield* requireMission(workspaceId);
            const project = yield* requireProject(row);
            yield* scriptRunner.killWorkspace(workspaceId);
            if (row.worktreePath !== null) {
              archiveMissionWorktree({
                projectRootPath: project.rootPath,
                worktreePath: row.worktreePath,
              });
            }
            const updated = yield* applyMissionUpdate({
              pendingApproval: null,
              status: "archived",
              worktreePath: null,
              workspaceId,
            });
            yield* broadcastProjectsChanged(
              updated.projectId,
              "mission_archived",
              workspaceId
            );
            return { mission: updated };
          });

        const missionAction = (
          workspaceId: string,
          action: MissionAction
        ): Effect.Effect<MissionActionOutcome, MissionError> => {
          switch (action) {
            case "approve_build":
              return approveBuild(workspaceId);
            case "complete_merge":
              return completeMerge(workspaceId);
            case "mark_done":
              return markDone(workspaceId);
            case "archive":
              return archiveMission(workspaceId);
          }
        };

        const missionTools: MissionToolExecutor = {
          createMission,
          getMission: (workspaceId, missionId) =>
            Effect.gen(function* () {
              yield* requireWorkspaceRow(workspaceId);
              const row = yield* Effect.orDie(
                historyStore.getWorkspaceRow(missionId)
              );
              return row !== null && row.kind === "mission" ? row : null;
            }),
          listMissions: (planWorkspaceId) =>
            Effect.gen(function* () {
              const plan = yield* requireWorkspaceRow(planWorkspaceId);
              return yield* Effect.orDie(
                historyStore.listProjectWorkspaces(plan.projectId)
              ).pipe(
                Effect.map((rows) =>
                  rows.filter((row) => row.kind === "mission")
                )
              );
            }),
          transitionMission,
        };

        const settings = createSettingsSurface({
          applyRoleConfig,
          emitWorkspaceConfigSnapshot,
          harnessIdFor,
          harnesses,
          hasActiveTurn: (workspaceId) => activeTurns.has(workspaceId),
          historyStore,
          overridesProfileFor,
          stageProfileSync: (workspaceId) => {
            pendingProfileSync.add(workspaceId);
          },
        });

        const handleCommand = (
          command: ClientCommand
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > => {
          switch (command.type) {
            case "chat.send": {
              return startTurn(command.workspaceId, command.text);
            }
            case "chat.queue": {
              return Effect.gen(function* () {
                if (!activeTurns.has(command.workspaceId)) {
                  // Idle workspace: leaving the message in the durable queue
                  // would strand it until some later turn, so run it now.
                  yield* startTurn(command.workspaceId, command.text);
                  return;
                }
                yield* Effect.orDie(
                  historyStore.enqueueQueuedMessage({
                    workspaceId: command.workspaceId,
                    text: command.text,
                  })
                );
                yield* emitQueueUpdated(command.workspaceId);
              });
            }
            case "chat.steer": {
              return Effect.gen(function* () {
                // Pop the steered message first so a concurrent auto-drain
                // cannot double-take it.
                const steered = yield* Effect.orDie(
                  historyStore.takeQueuedMessage(
                    command.workspaceId,
                    command.messageId
                  )
                );
                yield* emitQueueUpdated(command.workspaceId);
                if (steered === null) {
                  return;
                }
                const workspaceId = command.workspaceId;
                const harnessId = yield* hydrateWorkspaceState(workspaceId);
                const dialect = harnesses.dialect(harnessId);
                if (dialect.promptSteers) {
                  // Active workspace: steer concurrently (**Steer**).
                  if (activeTurns.has(workspaceId)) {
                    yield* startSteeringTurn(workspaceId, steered.text);
                    return;
                  }
                  yield* startTurn(workspaceId, steered.text);
                  return;
                }
                // `vibe-acp` (**Interrupt & send**): cancel the live turn and
                // run the steered text once that turn's prompt unwound.
                const cancelledTurnId = yield* requestCancel(workspaceId);
                if (cancelledTurnId !== null) {
                  const unwound = yield* awaitUnwindTurn(cancelledTurnId);
                  if (!unwound) {
                    // Hung prompt: recycle so the steered turn gets a fresh,
                    // responsive harness instead of queueing behind it.
                    yield* recycleConnection(workspaceId);
                  }
                }
                yield* startTurn(workspaceId, steered.text);
              });
            }
            case "chat.queueEdit": {
              return Effect.gen(function* () {
                const workspaceId = yield* Effect.orDie(
                  historyStore.editQueuedMessage({
                    messageId: command.messageId,
                    text: command.text,
                  })
                );
                if (workspaceId === null) {
                  return;
                }
                yield* emitQueueUpdated(workspaceId);
              });
            }
            case "chat.queueDelete": {
              return Effect.gen(function* () {
                const workspaceId = yield* Effect.orDie(
                  historyStore.deleteQueuedMessage(command.messageId)
                );
                if (workspaceId === null) {
                  return;
                }
                yield* emitQueueUpdated(workspaceId);
              });
            }
            case "workspace.resume": {
              return Effect.gen(function* () {
                const interrupted = yield* Effect.orDie(
                  historyStore.listInterruptedWorkspaces()
                );
                const targets =
                  command.workspaceIds === undefined
                    ? interrupted
                    : interrupted.filter((w) =>
                        command.workspaceIds?.includes(w.workspaceId)
                      );
                console.log(
                  "[chat-hub] workspace.resume",
                  targets.map((w) => w.workspaceId)
                );
                yield* Effect.forEach(
                  targets,
                  (info) =>
                    Effect.gen(function* () {
                      if (activeTurns.has(info.workspaceId)) {
                        return;
                      }
                      yield* startTurn(
                        info.workspaceId,
                        buildContinuationPrompt(info)
                      );
                    }),
                  { concurrency: "unbounded", discard: true }
                );
                yield* emitInterruptedSummary();
              });
            }
            case "chat.cancel": {
              return requestCancel(command.workspaceId).pipe(Effect.asVoid);
            }
            case "workspace.setConfig": {
              return Effect.gen(function* () {
                const { workspaceId, configId, value } = command;
                // Persist first (model/thinking only; mode is runtime-only so
                // it returns false without failing), then mirror into ACP.
                const persisted = yield* Effect.orDie(
                  historyStore.setWorkspaceConfigPref({
                    workspaceId,
                    configId,
                    value,
                  })
                );
                // A manual Model/Thinking edit is a local override: the
                // workspace stops following the active Profile's role config
                // until `workspace.resetToProfile`.
                if (persisted) {
                  yield* setOverridesProfile(workspaceId, true);
                }
                if (configId === "mode") {
                  // Permission mode is server state (spawn flag + request
                  // answering), not just an ACP option.
                  yield* applyPermissionMode(
                    workspaceId,
                    permissionModeFromAcpValue(value)
                  );
                }
                const live = connections.get(workspaceId);
                if (live === undefined) {
                  // No live session: the preference applies cleanly when the
                  // session opens next; replay the saved selection.
                  yield* emitWorkspaceConfigSnapshot(workspaceId);
                  return;
                }
                const updated = yield* live.connection
                  .setConfigOption(configId, value)
                  .pipe(
                    Effect.catch(() =>
                      Effect.succeed<readonly ConfigOptionDto[]>([])
                    )
                  );
                if (updated.length > 0) {
                  yield* applyConfigOptions(workspaceId, updated);
                  return;
                }
                console.warn(
                  "[chat-hub] set_config_option returned no options",
                  {
                    workspaceId,
                    configId,
                  }
                );
                const current = configByWorkspace.get(workspaceId);
                if (current !== undefined) {
                  yield* applyConfigOptions(
                    workspaceId,
                    withConfigValue(current, configId, value)
                  );
                }
              });
            }
            case "workspace.setHarness": {
              return Effect.gen(function* () {
                const { workspaceId } = command;
                if (
                  !harnesses.ids.includes(command.harnessId as AcpHarnessId)
                ) {
                  yield* broadcast({
                    type: "server.error",
                    workspaceId,
                    message: `unknown harness: ${command.harnessId}`,
                  });
                  return;
                }
                const harnessId = command.harnessId as AcpHarnessId;
                if (activeTurns.has(workspaceId)) {
                  yield* broadcast({
                    type: "server.error",
                    workspaceId,
                    message: "switch harnesses once this workspace is idle",
                  });
                  return;
                }
                const previous = yield* hydrateWorkspaceState(workspaceId);
                if (previous === harnessId) {
                  yield* emitWorkspaceConfigSnapshot(workspaceId);
                  return;
                }
                // ADR 0001 handoff: tear down ONLY this workspace's subprocess.
                // Existing `turns`/`blocks` keep their original harness
                // provenance; only the workspace pointer + session reset. The
                // timeline divider is deferred until the first turn actually
                // opens on the new harness (`attemptTurn`).
                yield* switchWorkspaceHarnessState(workspaceId, harnessId, {
                  clearPrefs: true,
                });
                yield* setOverridesProfile(workspaceId, true);
                console.log("[chat-hub] harness.selected", {
                  workspaceId,
                  from: previous,
                  to: harnessId,
                });
                yield* emitWorkspaceConfigSnapshot(workspaceId);
              });
            }
            case "workspace.resetToProfile": {
              return Effect.gen(function* () {
                const { workspaceId } = command;
                const row = yield* Effect.orDie(
                  historyStore.getWorkspaceRow(workspaceId)
                );
                if (row === null) {
                  yield* broadcast({
                    type: "server.error",
                    workspaceId,
                    message: `unknown workspace: ${workspaceId}`,
                  });
                  return;
                }
                if (activeTurns.has(workspaceId)) {
                  yield* broadcast({
                    type: "server.error",
                    workspaceId,
                    message:
                      "reset to the Profile default once this workspace is idle",
                  });
                  return;
                }
                yield* setOverridesProfile(workspaceId, false);
                yield* applyRoleConfig(workspaceId, roleForWorkspace(row));
                yield* emitWorkspaceConfigSnapshot(workspaceId);
              });
            }
            case "workspace.subscribe": {
              return Effect.gen(function* () {
                // Hydrate the persisted harness/permission mode before
                // replaying config so the composer chip is correct on the
                // first paint after a restart.
                yield* hydrateWorkspaceState(command.workspaceId);
                for (const [
                  permissionId,
                  entry,
                ] of pendingPermissions.entries()) {
                  if (
                    !entry.claimed &&
                    entry.workspaceId === command.workspaceId
                  ) {
                    console.log("[chat-hub] permission.replay", {
                      workspaceId: entry.workspaceId,
                      turnId: entry.turnId,
                      permissionId,
                      toolCallId: entry.payload.toolCallId,
                    });
                    yield* broadcast({
                      type: "acp.update",
                      workspaceId: entry.workspaceId,
                      turnId: entry.turnId,
                      seq: 0,
                      blockId: permissionId,
                      settled: false,
                      payload: entry.payload,
                    });
                    yield* broadcast({
                      type: "workspace.status",
                      workspaceId: entry.workspaceId,
                      status: "needs_approval",
                    });
                  }
                }
                // Queue + interruption state replay for reconnecting clients,
                // plus the live config options and last coalesced usage so a
                // fresh renderer reconstructs the composer and context state.
                yield* emitQueueUpdated(command.workspaceId);
                yield* emitWorkspaceConfigSnapshot(command.workspaceId);
                yield* emitUsageSnapshot(command.workspaceId);
                yield* emitInterruptedSummary();
              });
            }
            case "mission.action": {
              return Effect.gen(function* () {
                const outcome = yield* missionAction(
                  command.workspaceId,
                  command.action
                ).pipe(
                  Effect.catch((error: MissionError) =>
                    Effect.gen(function* () {
                      console.warn("[chat-hub] mission.action failed", {
                        action: command.action,
                        code: error.code,
                        workspaceId: command.workspaceId,
                      });
                      yield* broadcast({
                        type: "server.error",
                        workspaceId: command.workspaceId,
                        message: error.message,
                      });
                      return null;
                    })
                  )
                );
                if (outcome === null) {
                  return;
                }
                yield* emitWorkspaceConfigSnapshot(command.workspaceId);
              });
            }
            case "permission.reply": {
              const entry = pendingPermissions.get(command.permissionId);
              console.log("[chat-hub] permission.reply", {
                permissionId: command.permissionId,
                optionId: command.optionId,
                found: entry !== undefined,
                claimed: entry?.claimed ?? false,
              });
              if (entry !== undefined && !entry.claimed) {
                entry.claimed = true;
                return Effect.gen(function* () {
                  // `elicitation/create` answers a form (accept/decline +
                  // content); plain permissions answer a selected option.
                  const answer =
                    entry.kind === "elicitation"
                      ? elicitationReply(command)
                      : {
                          outcome: {
                            outcome: "selected",
                            optionId: command.optionId,
                          },
                        };
                  yield* Deferred.succeed(entry.deferred, answer);
                  yield* broadcast({
                    type: "workspace.status",
                    workspaceId: entry.workspaceId,
                    status: "streaming",
                  });
                });
              }
              return Effect.void;
            }
          }
        };

        // Announce interrupted workspaces at startup (no-op until the first
        // client connects; re-emitted on every WS connect and subscribe).
        yield* Effect.forkIn(hubScope)(emitInterruptedSummary());

        return {
          subscribe,
          registerConnection,
          broadcast,
          handleCommand,
          getMissionRow: (workspaceId: string) =>
            Effect.orDie(historyStore.getWorkspaceRow(workspaceId)),
          harnessAvailability: settings.harnessAvailability,
          settingsProfiles: settings.settingsProfiles,
          createProfile: (input) =>
            Effect.orDie(historyStore.createProfile(input)),
          updateProfile: settings.updateProfile,
          deleteProfile: settings.deleteProfile,
          setActiveProfile: settings.setActiveProfile,
          setHarnessBinaryPath: settings.setHarnessBinaryPath,
          discoverHarness: settings.discoverHarness,
          applyPlanProfileDefaults: settings.applyPlanProfileDefaults,
          availableCommands: (workspaceId: string) =>
            Effect.succeed(commandsByWorkspace.get(workspaceId) ?? []),
          contextUsage: (workspaceId: string) =>
            Effect.succeed(timelineFor(workspaceId).snapshot()),
          missionAction,
          missionTools,
        };
      })
    );
}
