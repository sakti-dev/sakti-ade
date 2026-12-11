import { randomUUID } from "node:crypto";
import fs from "node:fs";
import path from "node:path";

import {
  Context,
  Deferred,
  Duration,
  Effect,
  Exit,
  Fiber,
  Layer,
  Scope,
  Schema,
} from "effect";
import { ChildProcessSpawner } from "effect/process";
import type { Socket, SocketError } from "effect/socket/Socket";

import { maybeCheckCodedbSoon } from "../codedb/codedb-bundle.ts";
import { ensureCodedbIndex, seedCodedbIndex } from "../codedb/codedb-index.ts";
import { codedbMcpServerFor } from "../codedb/codedb-workspace.ts";
import { normalizeAvailableCommands } from "../harness/acp-available-commands.ts";
import { connect, harnessCommand } from "../harness/acp-client.ts";
import type {
  AcpConnection,
  AcpConnectionError,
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
} from "../harness/acp-dialect.ts";
import type {
  AcpDialect,
  AcpFrameRecord,
  AcpHarnessId,
} from "../harness/acp-dialect.ts";
import type {
  AcpMcpServer,
  AcpSessionStarted,
} from "../harness/acp-session-setup.ts";
import {
  AcpContextTimeline,
  toUsageEvent,
} from "../harness/context-timeline.ts";
import type { AcpContextUsage } from "../harness/context-timeline.ts";
import { makeNoopHarnessInstaller } from "../harness/harness-contracts.ts";
import type { HarnessInstaller } from "../harness/harness-contracts.ts";
import { createHarnessRegistry } from "../harness/harness-registry.ts";
import type {
  CreateHarnessRegistryOptions,
  HarnessRegistry,
} from "../harness/harness-registry.ts";
import { HistoryStore } from "../history/history-store.ts";
import type {
  MissionProgressDigest,
  MissionRowCreate,
  WorkspaceConfigPrefs,
} from "../history/history-store.ts";
import { logFor } from "../logging/logger.ts";
import {
  buildBuildPrompt,
  buildConflictRecoveryPrompt,
  buildContractFreezeNudgePrompt,
  buildContractFreezePrompt,
  buildMissionDirective,
  buildOnboardingPrompt,
  buildPlanDirective,
  buildVerifyPrompt,
  buildSpecifyPrompt,
  extractVerifyFindings,
  formatPlanProgressUpdateXml,
  MAX_VERIFY_ROUNDS,
  parseVerifyVerdict,
} from "../mission/mission-prompts.ts";
import type { MissionPromptContext } from "../mission/mission-prompts.ts";
import { missionError } from "../mission/mission-service.ts";
import type {
  CreateMissionInput,
  CreateMissionResult,
  LaunchWorkersResult,
  MissionActionOutcome,
  MissionError,
  MissionToolExecutor,
  PendingMaxBuildPlan,
  TransitionMissionInput,
} from "../mission/mission-service.ts";
import { buildSequentialOrchestrationSnapshot } from "../mission/orchestration-snapshot.ts";
import {
  buildPermissionRejectOutcome,
  evaluatePhasePermission,
  resolvePreToolUseRole,
} from "../mission/plan-whitelist.ts";
import { missionSlugFromId } from "../mission/spec-files.ts";
import { reapStaleAttempts } from "../orchestration/attempt-reaper.ts";
import {
  commitMissionContractChanges,
  workerWorktreesRoot,
} from "../orchestration/branch-integrator.ts";
import {
  buildDbOrchestrationSnapshot,
  buildOrchestrationStatusReport,
  createDagScheduler,
  dagFromSpecSummary,
  SCHEDULABLE_RUN_STATUSES,
  validateDagSpec,
} from "../orchestration/dag-scheduler.ts";
import type {
  DagMissionContext,
  DagScheduler,
  DagSchedulerCallbacks,
  LeaderWakeRef,
} from "../orchestration/dag-scheduler.ts";
import { LeaderWakeQueue } from "../orchestration/leader-wake-queue.ts";
import type { LeaderWake } from "../orchestration/leader-wake-queue.ts";
import { missionWorktreeLock } from "../orchestration/mission-worktree-lock.ts";
import { OrchestrationStore } from "../orchestration/orchestration-store.ts";
import type {
  ReceiptKeyInput,
  ReceiptSnapshot,
  RecordReceiptInput,
} from "../orchestration/orchestration-store.ts";
import type { ReviewTurnReservation } from "../orchestration/resumable-reviews.ts";
import type { WatchdogToolEvent } from "../orchestration/struggle-watchdog.ts";
import { sweepOrphanedWorktrees } from "../orchestration/worktree-sweeper.ts";
import {
  resolveProfileRole,
  roleForWorkspace,
} from "../profiles/profile-roles.ts";
import type {
  AcpAvailableCommandDto,
  AcpRegistryAgentDto,
  AcpToolKind,
  BlockPayload,
  BlockPayloadNotice,
  ApproveBuildGateDto,
  ApproveMissionGateDto,
  BuildExecutionMode,
  ClientCommand,
  ConfigOptionDto,
  HarnessAvailabilityDto,
  HarnessVerifyResultDto,
  InterruptedWorkspaceDto,
  MissionAction,
  MissionApprovalDto,
  MissionChangeReason,
  MissionConflictDto,
  MissionOrchestrationSnapshotDto,
  PermissionMode,
  PermissionQuestionDto,
  ProfileDto,
  ProfileRoleConfig,
  ProfileRoleId,
  ProfileRoles,
  ProjectWithWorkspacesDto,
  QuestionFieldDto,
  RegisterHarnessInput,
  ServerEvent,
  SettingsProfilesDto,
  WorkspaceRowDto,
} from "../protocol.ts";
import { ScriptRunner } from "../scripts/script-runner.ts";
import { make as makeKeyedLock } from "../shared/keyed-lock.ts";
import { TerminalManager } from "../terminal/terminal-manager.ts";
import {
  branchExists,
  resolveCurrentBranch,
  commitOnboardingChanges,
  gitDiffStat,
  readRangeDiff,
} from "../worktree/git.ts";
import {
  archiveMissionWorktree,
  createMissionWorktree,
  mergeMissionBranch,
  previewMissionWorktree,
  renameMissionBranch,
} from "../worktree/worktree-manager.ts";
import { runWorktreeSetup } from "../worktree/worktree-setup.ts";
import {
  createWakeDeliveryHandshake,
  MAX_WAKES_PER_DRAIN,
  selectWakesForDrain,
} from "./leader-wake-delivery.ts";
import {
  cachedOptionsForHarness,
  createSettingsSurface,
  resolveInitialWorkspaceHarness,
} from "./settings-surface.ts";
import { createCompletionGate } from "./startup-gate.ts";
import { WorkerPromptQueue } from "./worker-prompt-queue.ts";

export class ChatHubError extends new Schema.TaggedError<ChatHubError>()(
  "ChatHubError",
  {
    message: Schema.String,
  }
) {}

/** Default wait for an in-flight `session/prompt` to unwind after cancel. */
const DEFAULT_CANCEL_UNWIND_TIMEOUT_MS = 3000;

/**
 * Idle subprocess eviction defaults (T3-aligned): a harness that can
 * natively reattach (`session/load` / `session/resume`) is reaped after the
 * short idle TTL; one that cannot falls back to the long TTL so the SQLite
 * handoff stays the only restore path. A workspace pinned by in-flight work
 * (turn, steering, unclaimed permission) is evicted only once the pin budget
 * expires.
 */
const DEFAULT_IDLE_TIMEOUT_MS = 2 * 60 * 1000;
const DEFAULT_NO_RESUME_IDLE_TIMEOUT_MS = 30 * 60 * 1000;
const DEFAULT_MAX_IDLE_PIN_MS = 4 * 60 * 60 * 1000;

/**
 * Phase 5 post-settle defaults: how long a held turn waits at most, and the
 * quiet gap after the last background tool / permission before finalizing.
 */
const DEFAULT_POST_SETTLE_HOLD_TIMEOUT_MS = 30 * 60 * 1000;
const DEFAULT_POST_SETTLE_QUIET_DEBOUNCE_MS = 500;

/** User-visible marker text for a post-settle continuation turn. */
const POST_SETTLE_CONTINUATION_TEXT = "(background work continuation)";

/** Tool-call statuses that end background-work tracking. */
const TOOL_CALL_TERMINAL_STATUSES = new Set([
  "completed",
  "failed",
  "error",
  "cancelled",
]);

const CONTINUATION_PROMPT_MAX_CHARS = 500;

/** Completed-Mission digests echoed to a freshly spawned Plan session. */
const RECENT_PLAN_PROGRESS_LIMIT = 5;

/**
 * Removes and interrupts a registered per-workspace background fiber unless
 * the calling fiber is that fiber itself (e.g. an idle reaper or post-settle
 * hold finalizing its own connection).
 */
const interruptTrackedFiber = (
  fibers: Map<string, Fiber.Fiber<void, never>>,
  workspaceId: string
): Effect.Effect<void> =>
  Effect.gen(function* interruptTrackedFiber() {
    const fiber = fibers.get(workspaceId);
    if (fiber === undefined) {
      return;
    }
    fibers.delete(workspaceId);
    const currentFiberId = yield* Effect.fiberId;
    if (fiber.id !== currentFiberId) {
      yield* Fiber.interrupt(fiber).pipe(Effect.ignore);
    }
  });

const PRE_DISPATCH_EXIT_PATTERNS = [
  "exited",
  "closed",
  "stdin failed",
  "stdout",
  "epipe",
  "broken pipe",
  "killed",
] as const;

/**
 * True when an `AcpConnectionError` reflects a subprocess/transport death
 * before prompt dispatch (eligible for one automatic respawn retry), and false
 * for timeouts, sign-in failures, or locally settled turns.
 */
const isPreDispatchConnectionExit = (message: string): boolean => {
  const lower = message.toLowerCase();
  if (lower.includes("timed out") || lower.includes("settled before prompt")) {
    return false;
  }
  return PRE_DISPATCH_EXIT_PATTERNS.some((pattern) => lower.includes(pattern));
};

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

const verifyPromptFor = (
  mission: WorkspaceRowDto,
  defaultBranch: string | null
): string => {
  const baseBranch = mission.baseBranch ?? defaultBranch ?? "main";
  const diff =
    mission.worktreePath === null
      ? ""
      : readRangeDiff(mission.worktreePath, baseBranch, "HEAD");
  return buildVerifyPrompt({
    diff,
    maxRounds: MAX_VERIFY_ROUNDS,
    round: mission.verifyRound + 1,
    specSummary: mission.specSummary,
    worktreePath: mission.worktreePath,
  });
};

interface Subscriber {
  readonly send: (event: ServerEvent) => Effect.Effect<void, unknown>;
}

interface ActiveTurn {
  turnId: string;
  /** Role brief of the Mission lifecycle turn this run belongs to. */
  missionStep?: "verify" | undefined;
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

/** How often `ChatHub` sweeps the watchdog for silent worker attempts. */
const WATCHDOG_SWEEP_INTERVAL_MS = 15_000;

/**
 * How long `workspace.resume` waits for boot recovery before proceeding.
 * Recovery settlements are compare-and-set guarded, so acting after a timeout
 * is safe; hanging Resume All forever is not.
 */
const RECOVERY_GATE_TIMEOUT_MS = 60_000;

/** How often `ChatHub` reaps orphaned worker worktrees after the boot sweep. */
const WORKTREE_SWEEP_INTERVAL_MS = 60 * 60 * 1000;

/**
 * Normalizes a settled ACP tool call into the watchdog's status vocabulary: a
 * zero-exit `completed` command is progress, anything else that finished is a
 * failure the watchdog counts.
 */
const toWatchdogToolEvent = (
  payload: Extract<BlockPayload, { kind: "tool_call" }>
): WatchdogToolEvent => {
  const settled =
    payload.status === "pending"
      ? "pending"
      : payload.status === "error" ||
          (payload.exitCode !== undefined && payload.exitCode !== 0)
        ? "failed"
        : "completed";
  const errorText = settled === "failed" ? payload.output : undefined;
  return {
    ...(errorText === undefined ? {} : { errorText }),
    ...(payload.locations === undefined
      ? {}
      : { filePaths: payload.locations.map((location) => location.path) }),
    ...(payload.toolCallId === undefined
      ? {}
      : { toolCallId: payload.toolCallId }),
    status: settled,
    toolKind: payload.toolKind,
    ...(payload.toolName === undefined ? {} : { toolName: payload.toolName }),
  };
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
  | {
      readonly action: "accept";
      readonly content: Readonly<Record<string, string | readonly string[]>>;
    }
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
    update.kind === undefined
      ? (prev?.toolKind ?? "other")
      : asToolKind(update.kind);
  const toolName = inferToolName(update, prev?.toolName, title, toolKind);
  const rawInput =
    update.rawInput === undefined ? prev?.rawInput : update.rawInput;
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
    ...(toolName === undefined ? {} : { toolName }),
    ...(rawInput === undefined ? {} : { rawInput }),
    ...(output === undefined ? {} : { output }),
    ...(exitCode === undefined ? {} : { exitCode }),
    ...(locations === undefined ? {} : { locations }),
  };
};

/**
 * Leader-facing orchestration mutations that are receipt-guarded: replaying one
 * ACP tool call returns the result the first execution produced instead of
 * running the mutation twice. Read-only tools stay unguarded.
 */
const RECEIPT_GUARDED_TOOL_NAMES = new Set([
  "complete_task",
  "manage_task",
  "message_worker",
]);

/** Cap on remembered ACP calls per (workspace, tool) before the oldest drops. */
const MAX_PENDING_TOOL_CALLS = 32;

/** Object keys sorted at every depth, so equal args always stringify equal. */
const sortJsonKeys = (value: unknown): unknown => {
  if (Array.isArray(value)) {
    return value.map(sortJsonKeys);
  }
  if (value === null || typeof value !== "object") {
    return value;
  }
  const sorted: Record<string, unknown> = {};
  for (const key of Object.keys(value).sort()) {
    sorted[key] = sortJsonKeys((value as Record<string, unknown>)[key]);
  }
  return sorted;
};

/** Stable JSON of a tool's arguments, used to pair an ACP call with its run. */
export const stableToolJson = (value: unknown): string =>
  JSON.stringify(sortJsonKeys(value) ?? null);

/**
 * The guarded tool a harness-reported tool name refers to. Harnesses decorate
 * MCP names (`sakti__manage_task`, `mcp.sakti.complete_task`), so a suffixed
 * match keeps the guard working across dialects.
 */
export const guardedToolName = (rawName: string): string | undefined => {
  const name = rawName.trim().toLowerCase();
  for (const guarded of RECEIPT_GUARDED_TOOL_NAMES) {
    if (
      name === guarded ||
      name.endsWith(`__${guarded}`) ||
      name.endsWith(`.${guarded}`) ||
      name.endsWith(`:${guarded}`)
    ) {
      return guarded;
    }
  }
  return undefined;
};

/** ACP tool call ids waiting for the orchestration executor they belong to. */
export interface ToolCallIdRegistry {
  /**
   * Forgets every pending id of one workspace. A replay never crosses a turn,
   * so the registry is cleared at turn start and turn end: a stale entry must
   * never hand a later call an id whose receipt is already recorded, because
   * that would replay a cached success for a mutation nobody ran.
   */
  readonly clear: (workspaceId: string) => void;
  /** The pending ACP call id for this tool and argument set, consumed once. */
  readonly claim: (input: {
    readonly argsJson: string;
    readonly toolName: string;
    readonly workspaceId: string;
  }) => string | undefined;
  /** Remembers one ACP call announced for a receipt-guarded tool. */
  readonly note: (input: {
    readonly argsJson: string;
    readonly toolCallId: string;
    readonly toolName: string;
    readonly workspaceId: string;
  }) => void;
}

/**
 * Correlates an ACP tool call with the orchestration executor it invokes.
 *
 * The executors run behind the `/mcp` transport, which never sees the ACP
 * `toolCallId` the harness assigned to the call, so the hub records the ids the
 * ACP frames announce and each executor claims the one whose arguments match
 * its own input. A call that is never announced with matching arguments claims
 * nothing and runs unguarded — the safe direction, because the receipt only
 * ever protects against a harness replaying one tool call.
 */
export const createToolCallIdRegistry = (): ToolCallIdRegistry => {
  const pending = new Map<string, { argsJson: string; toolCallId: string }[]>();
  const keyOf = (workspaceId: string, toolName: string): string =>
    `${workspaceId}\u0000${toolName}`;
  return {
    clear: (workspaceId) => {
      for (const key of [...pending.keys()]) {
        if (key.startsWith(`${workspaceId}\u0000`)) {
          pending.delete(key);
        }
      }
    },
    claim: ({ argsJson, toolName, workspaceId }) => {
      const key = keyOf(workspaceId, toolName);
      const entries = pending.get(key);
      if (entries === undefined) {
        return;
      }
      const index = entries.findIndex((entry) => entry.argsJson === argsJson);
      const claimed = index === -1 ? undefined : entries[index];
      if (claimed === undefined) {
        return;
      }
      entries.splice(index, 1);
      if (entries.length === 0) {
        pending.delete(key);
      }
      return claimed.toolCallId;
    },
    note: ({ argsJson, toolCallId, toolName, workspaceId }) => {
      if (!RECEIPT_GUARDED_TOOL_NAMES.has(toolName)) {
        return;
      }
      const key = keyOf(workspaceId, toolName);
      const entries = pending.get(key) ?? [];
      entries.push({ argsJson, toolCallId });
      while (entries.length > MAX_PENDING_TOOL_CALLS) {
        entries.shift();
      }
      pending.set(key, entries);
    },
  };
};

/** The ledger surface `withToolReceipt` needs; `OrchestrationStore` fits. */
export interface ToolReceiptLedger {
  readonly peekReceipt: (input: ReceiptKeyInput) => ReceiptSnapshot | null;
  readonly recordReceipt: (input: RecordReceiptInput) => void;
}

/**
 * Receipt-guards one leader orchestration tool call.
 *
 * A call with a known ACP `toolCallId` peeks the ledger first, so a harness
 * retry of that same call replays the stored result instead of running the
 * mutation again; a first execution runs the executor and records its JSON
 * result. The peek and the record are two statements around an `await`, which
 * would be racy for a correctness guard — that is acceptable here because the
 * underlying store mutations are already compare-and-set guarded (attempt
 * claims, settlements, task transitions). This receipt is UX-level replay
 * protection against an ACP retry of one tool call, not the correctness
 * boundary.
 *
 * A call with no `toolCallId` is not guarded at all rather than deduplicated
 * under one empty id, and a failed execution records nothing so a genuine retry
 * can surface the error again.
 *
 * The accepted crash window: a mutation can land and the process die before the
 * receipt is written, so a retried call runs again and gets a truthful
 * `LifecycleConflictError` instead of the first result. That is deliberate —
 * the compare-and-set guards are the correctness boundary, and moving receipts
 * into the mutation transaction would only buy a friendlier message. Stop
 * hunting for it here.
 */
export const withToolReceipt = <A, E, R>(input: {
  readonly commandType: string;
  readonly ledger: ToolReceiptLedger;
  readonly run: Effect.Effect<A, E, R>;
  readonly scopeId: string;
  readonly toolCallId: string | undefined;
}): Effect.Effect<A, E, R> =>
  Effect.gen(function* toolReceipt() {
    const { commandType, ledger, scopeId, toolCallId } = input;
    if (toolCallId === undefined || toolCallId.length === 0) {
      return yield* input.run;
    }
    const stored = ledger.peekReceipt({ requestId: toolCallId, scopeId });
    if (stored !== null) {
      return JSON.parse(stored.resultJson) as A;
    }
    const result = yield* input.run;
    const resultJson = JSON.stringify(result);
    if (resultJson !== undefined) {
      ledger.recordReceipt({
        commandType,
        requestId: toolCallId,
        resultJson,
        scopeId,
      });
    }
    return result;
  });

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
    return Effect.gen(function* overridesProfileFor() {
      const stored = yield* Effect.orDie(
        historyStore.getWorkspaceOverridesProfile(workspaceId)
      );
      cache.set(workspaceId, stored);
      return stored;
    });
  },
  setOverridesProfile: (workspaceId, overrides) =>
    Effect.gen(function* setOverridesProfile() {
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
  }) =>
  (
    workspaceId: string,
    nextHarnessId: AcpHarnessId,
    options?: { readonly clearPrefs?: boolean | undefined }
  ): Effect.Effect<void> =>
    Effect.gen(function* createWorkspaceHarnessSwitcher() {
      const {
        configByWorkspace,
        harnessByWorkspace,
        historyStore,
        initializedSessions,
        recycleConnection,
        timelines,
      } = deps;
      yield* recycleConnection(workspaceId);
      harnessByWorkspace.set(workspaceId, nextHarnessId);
      configByWorkspace.delete(workspaceId);
      timelines.delete(workspaceId);
      initializedSessions.delete(workspaceId);

      // Phase 7: restore the target harness's last confirmed native session
      // from `workspace_harness_sessions` if one exists (`A -> B -> A`),
      // leaving unconfirmed first-turn-failed sessions (`handoffPending &&
      // lastSeenTurnSeq === 0`) unattached so the handoff runs cleanly.
      const savedForNext = yield* Effect.orDie(
        historyStore.getWorkspaceHarnessSession(workspaceId, nextHarnessId)
      );
      const restoredSessionId =
        savedForNext !== null &&
        (!savedForNext.handoffPending || savedForNext.lastSeenTurnSeq > 0)
          ? savedForNext.harnessSessionId
          : null;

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
/** Maps a failed worktree preview/creation reason onto the Mission error taxonomy. */
const worktreeErrorCode = (
  reason: string
): "not_a_git_repository" | "worktree_creation_failed" =>
  reason === "not_git_repo" || reason === "no_head"
    ? "not_a_git_repository"
    : "worktree_creation_failed";

/** Prompt framing for one Mission row (never null for missions). */
const missionPromptContext = (
  row: WorkspaceRowDto,
  baseBranch: string
): MissionPromptContext => ({
  baseBranch,
  branchName: row.branch,
  goal: row.goal ?? row.name,
  missionSlug: missionSlugFromId(row.id),
  name: row.name,
  specSummary: row.specSummary,
  workflow: row.workflow ?? "full",
  worktreePath: row.worktreePath,
});

/** Branch name for a Mission rename request, normalized to `sakti/*`. */
const toMissionBranch = (candidate: string): string => {
  const trimmed = candidate.trim();
  const withoutPrefix = trimmed.startsWith("sakti/")
    ? trimmed.slice("sakti/".length)
    : trimmed;
  const slug = withoutPrefix
    .toLowerCase()
    .replaceAll(/[^a-z0-9]+/gu, "-")
    .replaceAll(/^-+|-+$/gu, "")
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

const orchestrationSnapshotFor = (
  row: WorkspaceRowDto
): MissionOrchestrationSnapshotDto =>
  buildSequentialOrchestrationSnapshot({
    approval: row.pendingApproval,
    branch: row.branch,
    goal: row.goal,
    id: row.id,
    phase: row.phase,
    verifyRound: row.verifyRound,
    specSummary: row.specSummary,
    status: row.status,
  });

/** Standing role directive and MCP tool instructions for one workspace row. */
const roleDirectiveForRow = (
  row: WorkspaceRowDto,
  project: ProjectRow | null,
  recentProgress?: readonly MissionProgressDigest[] | undefined
): string | null => {
  if (row.kind === "plan") {
    return buildPlanDirective({
      baseBranch: project?.defaultBranch ?? "main",
      projectName: project?.name ?? row.projectId,
      rootPath: project?.rootPath ?? process.cwd(),
      ...(recentProgress === undefined ? {} : { recentProgress }),
    });
  }
  if (row.kind === "worker") {
    // A worker implements exactly one orchestration task; its prompt already
    // carries the task brief and the `message_leader` / `complete_task`
    // instructions, so no Mission lifecycle directive may be layered on top.
    return null;
  }
  if (
    row.phase === "onboarding" ||
    row.phase === "specify" ||
    row.phase === "build" ||
    row.phase === "verify"
  ) {
    return buildMissionDirective(
      row.phase,
      missionPromptContext(
        row,
        row.baseBranch ?? project?.defaultBranch ?? "main"
      )
    );
  }
  return null;
};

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
    /** Desktop Mission actions (approve, dismiss, merge, mark done, archive). */
    readonly missionAction: (
      workspaceId: string,
      action: MissionAction,
      options?: {
        readonly mode?: BuildExecutionMode | undefined;
        readonly baseBranch?: string | undefined;
      }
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
    readonly listRegistryHarnesses: (
      query?: string | undefined
    ) => Effect.Effect<readonly AcpRegistryAgentDto[], never>;
    readonly registerHarness: (input: RegisterHarnessInput) => Effect.Effect<
      {
        readonly harnesses: readonly HarnessAvailabilityDto[];
        readonly error?: string | undefined;
      },
      never
    >;
    readonly unregisterHarness: (harnessId: string) => Effect.Effect<
      {
        readonly ok: boolean;
        readonly harnesses: readonly HarnessAvailabilityDto[];
        readonly error?: string | undefined;
      },
      never
    >;
    readonly installHarness: (
      harnessId: string
    ) => Effect.Effect<readonly HarnessAvailabilityDto[], never>;
    readonly uninstallHarness: (
      harnessId: string
    ) => Effect.Effect<readonly HarnessAvailabilityDto[], never>;
    readonly verifyHarness: (
      harnessId: string
    ) => Effect.Effect<HarnessVerifyResultDto, never>;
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
    /**
     * Managed ACP provider installer (registry search, install/uninstall)
     * for the Settings surface; defaults to a no-op installer when omitted.
     */
    readonly harnessInstaller?: HarnessInstaller | undefined;
    /** Root for managed Mission worktrees (`<userData>/worktrees`). */
    readonly worktreesRoot: string;
    /**
     * Built-in `/mcp` server advertised on ACP `session/new`. The second
     * argument is the workspace's resolved root, `undefined` before a workspace
     * has one, so implementations can scope entries — such as `codedb` — to the
     * directory the harness will actually run in.
     */
    readonly mcpServersFor?:
      | ((
          workspaceId: string,
          workspaceCwd?: string | undefined
        ) => readonly AcpMcpServer[])
      | undefined;
    readonly cancelUnwindTimeoutMs?: number | undefined;
    /**
     * Idle TTL (ms) for evicting a live ACP subprocess whose harness supports
     * native restore (`session/load` / `session/resume`); defaults to
     * `2 * 60 * 1000`.
     */
    readonly idleTimeoutMs?: number | undefined;
    /**
     * Idle TTL (ms) for harnesses without native restore (the next turn
     * replays the SQLite handoff); defaults to `30 * 60 * 1000`.
     */
    readonly noResumeIdleTimeoutMs?: number | undefined;
    /**
     * Maximum time (ms) a workspace may stay pinned (active turn, steering,
     * unclaimed permission, background work) before the idle reaper evicts
     * it anyway; defaults to `4 * 60 * 60 * 1000`.
     */
    readonly maxIdlePinMs?: number | undefined;
    /**
     * Bound (ms) for each ACP handshake RPC (`initialize`, `session/new`,
     * `session/resume`, `session/load`); defaults to 30s. A hung handshake
     * fails the turn cleanly (or falls back to `session/new`) instead of
     * wedging the workspace.
     */
    readonly startupTimeoutMs?: number | undefined;
    /**
     * Replay-idle gap (ms) for `session/load` restore attempts; defaults to
     * 2s. Once replayed `session/update` traffic starts, this much silence
     * makes the session ready provisionally.
     */
    readonly sessionLoadReplayIdleGapMs?: number | undefined;
    /**
     * Prompt inactivity watchdog override (ms): an active `session/prompt`
     * that goes silent for this long fails with
     * `"prompt timed out due to inactivity"` and recycles the connection.
     * Defaults to the dialect's `promptInactivityTimeoutMs` (15min on
     * Antigravity, off on `vibe-acp`); set explicitly for fast tests.
     */
    readonly promptInactivityTimeoutMs?: number | undefined;
    /**
     * Post-settle hold safety bound (ms, Phase 5): a turn whose
     * `session/prompt` resolved while background tools still run is
     * finalized at the latest after this long. Defaults to the dialect's
     * `postSettleHoldTimeoutMs` (30min on Antigravity).
     */
    readonly postSettleHoldTimeoutMs?: number | undefined;
    /**
     * Post-settle quiet debounce (ms, Phase 5): once no background tools or
     * unclaimed permissions remain, wait this long for further frames before
     * finalizing the held/continuation turn. Defaults to 500ms.
     */
    readonly postSettleQuietDebounceMs?: number | undefined;
  }): Layer.Layer<
    ChatHub,
    never,
    | HistoryStore
    | ScriptRunner
    | TerminalManager
    | ChildProcessSpawner.ChildProcessSpawner
  > =>
    Layer.effect(
      ChatHub,
      Effect.gen(function* layer() {
        const historyStore = yield* HistoryStore;
        const scriptRunner = yield* ScriptRunner;
        const terminalManager = yield* TerminalManager;
        // Captured so Mission helpers can fork turns without leaking the
        // spawner requirement into the `/mcp` transport signature.
        const spawner = yield* ChildProcessSpawner.ChildProcessSpawner;
        // Turn fibers outlive the WS request that spawned them: fork onto the
        // hub's own layer scope, torn down only when the layer closes.
        const hubScope = yield* Scope.Scope;

        const subscribers = new Set<Subscriber>();
        const activeTurns = new Map<string, ActiveTurn>();
        const reviewTurnLock = yield* makeKeyedLock<string>();
        /** Live ACP subprocess plus the dialect and spawn-time permission flags. */
        interface WorkspaceConnection {
          readonly connection: AcpConnection;
          readonly harnessId: AcpHarnessId;
          readonly dialect: AcpDialect;
          /** Spawned with `--dangerously-skip-permissions` (`agy` full access). */
          readonly launchedWithSkipPermissions: boolean;
          /**
           * Monotonic per-connection stamp: an `onExit` from a recycled
           * predecessor must never evict the replacement connection.
           */
          readonly generation: number;
          /**
           * Whether the harness advertises native restore (`session/load` /
           * `session/resume`); refreshed every time `ensureSession` resolves
           * and selects the idle TTL.
           */
          supportsNativeRestore: boolean;
          /**
           * The session id this connection opened/resumed; post-settle
           * continuation only accepts frames for this session.
           */
          sessionId: string | undefined;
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
        // Monotonic stamp handed to each spawned connection (see
        // `WorkspaceConnection.generation`).
        let connectionGenerationCounter = 0;
        // Bounded idle eviction (TTL reaper + smart pinning): one pending
        // timer fiber per workspace, guarded by a generation counter so a
        // stale timer never evicts a rescheduled/replaced connection.
        const idleEvictionFibers = new Map<string, Fiber.Fiber<void, never>>();
        const idleGeneration = new Map<string, number>();
        let idleGenerationCounter = 0;
        const pinnedSinceMs = new Map<string, number>();
        // Phase 5: background work tracking + post-settle continuation holds.
        interface PostSettleHold {
          readonly turnId: string;
          readonly kind: "deferred" | "continuation";
          readonly holdTimeoutMs: number;
          readonly quietDebounceMs: number;
          lastActivityAt: number;
        }
        const runningBackgroundTools = new Map<string, Map<string, string>>();
        /**
         * ACP tool call ids of the leader's orchestration mutations, recorded
         * from the tool-call frames and claimed by the executors those frames
         * announce (see `createToolCallIdRegistry`).
         */
        const leaderToolCalls = createToolCallIdRegistry();
        const postSettleHolds = new Map<string, PostSettleHold>();
        const postSettleFibers = new Map<string, Fiber.Fiber<void, never>>();
        const postSettleQuietDebounceMs =
          options.postSettleQuietDebounceMs ??
          DEFAULT_POST_SETTLE_QUIET_DEBOUNCE_MS;
        const hasPendingBackgroundWork = (workspaceId: string): boolean =>
          (runningBackgroundTools.get(workspaceId)?.size ?? 0) > 0 ||
          postSettleHolds.has(workspaceId);
        const notePostSettleActivity = (workspaceId: string): void => {
          const hold = postSettleHolds.get(workspaceId);
          if (hold !== undefined) {
            hold.lastActivityAt = Date.now();
          }
        };
        const idleTimeoutMs = options.idleTimeoutMs ?? DEFAULT_IDLE_TIMEOUT_MS;
        const noResumeIdleTimeoutMs =
          options.noResumeIdleTimeoutMs ?? DEFAULT_NO_RESUME_IDLE_TIMEOUT_MS;
        const maxIdlePinMs = options.maxIdlePinMs ?? DEFAULT_MAX_IDLE_PIN_MS;
        // When `build` calls `/mcp transition_mission({ to: "verify" })`
        // inside its own active turn, defer launching the fresh verify session
        // until that build turn unwinds in `endTurn` instead of killing it
        // mid-HTTP response.
        const pendingVerifies = new Set<string>();
        // Missions in `max` mode whose Leader already got its single **Contract
        // Freeze** nudge, so a Leader that never calls `launch_workers` cannot
        // spin `endTurn` into an endless wake-up loop.
        const maxBuildNudged = new Set<string>();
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
        // Registered ACP providers (`registered_providers`, migration 11)
        // hydrate from SQLite so registry/custom entries survive restarts;
        // the managed installer drives install/uninstall from Settings.
        const registeredProviders = yield* Effect.orDie(
          historyStore.listRegisteredProviders()
        );
        const harnessInstaller =
          options.harnessInstaller ??
          options.harnessOptions?.installer ??
          makeNoopHarnessInstaller();
        const harnesses = createHarnessRegistry({
          ...options.harnessOptions,
          ...(options.harnessScriptPath === undefined
            ? {}
            : { harnessScriptPath: options.harnessScriptPath }),
          binaryOverrides: {
            ...storedOverrides,
            ...options.harnessOptions?.binaryOverrides,
          },
          registeredProviders,
          installer: harnessInstaller,
        });
        // Per-workspace harness + permission mode. Both are hydrated from
        // SQLite on subscribe/first turn, and reset by `workspace.setHarness`.
        const harnessByWorkspace = new Map<string, AcpHarnessId>();
        const permissionModeByWorkspace = new Map<string, PermissionMode>();
        // A `full_access` -> restricted downgrade must recycle only that
        // workspace's subprocess, and only once its in-flight turn unwinds.
        const pendingRecycles = new Set<string>();
        // Worker workspaces whose live turn was cancelled by an immediate steer
        // (Interrupt & send): the unwind is not a missing report, so the
        // turn-stop heuristic must not count it as a failed attempt.
        const steerCancels = new Set<string>();
        // Worker workspaces a human cancelled through `chat.cancel`: not a
        // missing report, so the attempt settles `cancelled`, not failed.
        const userCancels = new Set<string>();
        // Leader wake briefs that arrived while the Leader already had an
        // active turn: delivered when the turn ends instead of being dropped.
        const leaderWakeQueue = new LeaderWakeQueue();
        // Wake rows that a forked turn is carrying: confirmed when the turn
        // exists, dropped (row stays `pending`) when it never started.
        const wakeDelivery = createWakeDeliveryHandshake();
        // Worker prompts that arrive while their workspace already has an
        // active turn: delivered when that turn ends instead of dropped (a
        // dropped prompt wedged the attempt in `starting` forever).
        const workerPromptQueue = new WorkerPromptQueue();
        // Like Orca's staged `pendingProviderSwitch`: a Profile update or
        // activation while a turn streams waits until the turn goes idle.
        const pendingProfileSync = new Set<string>();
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
         * Whether `codedb mcp` reaches this workspace's harness sessions. The
         * `codedb` permission guard only redirects shell and built-in search
         * while the MCP tools replacing them are actually attached.
         */
        const codedbActiveFor = (
          workspaceId: string,
          workspaceCwd: string
        ): boolean =>
          (options.mcpServersFor?.(workspaceId, workspaceCwd) ?? []).some(
            (server) => server.name === "codedb"
          );

        /**
         * Resolves the workspace's harness (and permission mode) from SQLite
         * the first time it is needed, so a workspace switched or parked in
         * `full_access` before an app restart keeps its dialect
         * (`promptSteers`, `compactionUsageIsStale`) and spawn flag.
         */
        const hydrateWorkspaceState = (
          workspaceId: string
        ): Effect.Effect<AcpHarnessId> =>
          Effect.gen(function* hydrateWorkspaceState() {
            const cached = harnessByWorkspace.get(workspaceId);
            if (cached !== undefined) {
              return cached;
            }
            const session = yield* Effect.orDie(
              historyStore.getWorkspaceSession(workspaceId)
            );
            const harnessId =
              session?.harnessId == null
                ? yield* resolveInitialWorkspaceHarness({
                    harnesses,
                    historyStore,
                    overridesProfileFor,
                    workspaceId,
                  })
                : harnesses.normalize(session.harnessId);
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
          Effect.gen(function* profileRoleConfig() {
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
          workspaceId: string,
          active: ActiveTurn,
          kind: "text" | "thinking"
        ): Effect.Effect<void> =>
          Effect.gen(function* settleOpenBlock() {
            const open = active.openBlocks.get(kind);
            if (open === undefined) {
              return;
            }
            yield* Effect.orDie(historyStore.settleBlock(open.blockId));
            active.openBlocks.delete(kind);
            // Broadcast the settle so live clients end the block's UI (e.g.
            // the thinking streaming caret) mid-turn instead of waiting for
            // the next part or turn end.
            yield* broadcast({
              type: "acp.update",
              workspaceId,
              turnId: active.turnId,
              seq: open.seq,
              blockId: open.blockId,
              payload: { kind, text: "" },
              settled: true,
            });
          });

        const handleChunk = (
          workspaceId: string,
          active: ActiveTurn,
          kind: "text" | "thinking",
          text: string
        ): Effect.Effect<void> =>
          Effect.gen(function* handleChunk() {
            if (text.length === 0) {
              return;
            }
            if (kind === "text") {
              // Mission verify turns are judged by their streamed text.
              active.transcript += text;
            }
            const otherKind = kind === "text" ? "thinking" : "text";
            yield* settleOpenBlock(workspaceId, active, otherKind);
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
          Effect.gen(function* handleToolCall() {
            if (update.toolCallId === undefined) {
              return;
            }
            // Close any preceding text/thinking block so prose after tool calls
            // gets its own blockId/seq instead of appending to pre-tool prose.
            yield* settleOpenBlock(workspaceId, active, "thinking");
            yield* settleOpenBlock(workspaceId, active, "text");
            const payload = mergeToolCallPayload(
              active.toolCalls.get(update.toolCallId),
              update
            );
            const firstFrame = !active.toolCalls.has(update.toolCallId);
            active.toolCalls.set(update.toolCallId, payload);
            // First sight of a receipt-guarded orchestration call: remember its
            // ACP id so the executor it is about to invoke can replay a retry
            // of this exact call instead of re-running the mutation.
            const guardedName =
              payload.toolName === undefined
                ? undefined
                : guardedToolName(payload.toolName);
            if (firstFrame && guardedName !== undefined) {
              leaderToolCalls.note({
                argsJson: stableToolJson(payload.rawInput ?? {}),
                toolCallId: update.toolCallId,
                toolName: guardedName,
                workspaceId,
              });
            }
            logFor("chat-hub").info({
              event: "tool_call",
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
            // Worker attempts feed the struggle watchdog; every other
            // workspace is simply not registered, so this is a cheap no-op.
            yield* scheduler.handleWatchdogToolEvent(
              workspaceId,
              toWatchdogToolEvent(payload)
            );
          });

        const handlePermissionRequest = (
          workspaceId: string,
          active: ActiveTurn,
          update: AcpUpdateFrame
        ): Effect.Effect<void> =>
          Effect.gen(function* handlePermissionRequest() {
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
            // A worker blocked on a prompt is not struggling: pause its idle
            // timer until the permission is answered or cancelled.
            yield* scheduler.handleWatchdogPermissionWait(workspaceId, true);
            yield* broadcast({
              type: "workspace.status",
              workspaceId,
              status: "needs_approval",
            });
          });

        /**
         * Inbound `elicitation/create`: banned — decline immediately so built-in
         * question tools never stall or render inline forms.
         */
        const handleElicitationRequest = (
          workspaceId: string,
          _params: unknown
        ): Effect.Effect<unknown> =>
          Effect.sync(() => {
            logFor("chat-hub").info({
              event: "elicitation.auto_rejected",
              workspaceId,
            });
            return { action: "decline" };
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
          if (
            update.sessionUpdate === "tool_call" ||
            update.sessionUpdate === "tool_call_update"
          ) {
            trackBackgroundTool(workspaceId, update);
          }
          return Effect.gen(function* handleNotification() {
            let active = activeTurns.get(workspaceId);
            if (active === undefined) {
              active = yield* maybeOpenContinuationTurn(
                workspaceId,
                params,
                update.sessionUpdate ?? ""
              );
            }
            if (active === undefined) {
              return;
            }
            notePostSettleActivity(workspaceId);
            const chunkText =
              update.content && !Array.isArray(update.content)
                ? ((update.content as { text?: string }).text ?? "")
                : "";
            switch (update.sessionUpdate) {
              case "agent_message_chunk": {
                if (active.absorbCompaction) {
                  // Raw compaction churn stays out of normal chat bubbles; it
                  // settles into the single notice block at turn end.
                  return;
                }
                yield* handleChunk(workspaceId, active, "text", chunkText);
                yield* scheduler.handleWatchdogOutput(workspaceId);
                return;
              }
              case "agent_thought_chunk": {
                if (active.absorbCompaction) {
                  return;
                }
                yield* handleChunk(workspaceId, active, "thinking", chunkText);
                yield* scheduler.handleWatchdogOutput(workspaceId);
                return;
              }
              case "tool_call":
              case "tool_call_update": {
                yield* handleToolCall(workspaceId, active, update);
                return;
              }
              case "request_permission": {
                yield* handlePermissionRequest(workspaceId, active, update);
                return;
              }
              default: {
                return;
              }
            }
          });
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
          Effect.gen(function* registerConnection() {
            const reader = yield* socket.reader.pipe(Scope.provide(hubScope));
            const writer = yield* socket.writer.pipe(Scope.provide(hubScope));

            const subscriber: Subscriber = {
              send: (event: ServerEvent) => writer.write(JSON.stringify(event)),
            };
            yield* Effect.gen(function* registerConnection() {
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
                    Effect.gen(function* pump() {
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

        /** True when the workspace has an unclaimed (unanswered) permission. */
        const hasUnclaimedPendingPermission = (
          workspaceId: string
        ): boolean => {
          for (const entry of pendingPermissions.values()) {
            if (entry.workspaceId === workspaceId && !entry.claimed) {
              return true;
            }
          }
          return false;
        };

        /**
         * Cancels every unclaimed pending permission of a workspace with a
         * `cancelled` outcome so the harness-side request resolves instead of
         * hanging. Used by `endTurn` and by the connection `onExit` path.
         */
        const cancelPendingPermissions = (
          workspaceId: string
        ): Effect.Effect<void> =>
          Effect.gen(function* cancelPendingPermissions() {
            for (const [permId, entry] of pendingPermissions.entries()) {
              if (entry.workspaceId === workspaceId && !entry.claimed) {
                entry.claimed = true;
                pendingPermissions.delete(permId);
                yield* Deferred.succeed(entry.deferred, {
                  outcome: { outcome: "cancelled" },
                });
              }
            }
            yield* scheduler.handleWatchdogPermissionWait(workspaceId, false);
          });

        const getOrCreateConnection = (
          workspaceId: string
        ): Effect.Effect<
          AcpConnection,
          ChatHubError,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* getOrCreateConnection() {
            const existing = connections.get(workspaceId);
            if (existing !== undefined) {
              if (existing.connection.isAlive()) {
                return existing.connection;
              }
              // The subprocess died (crash / external kill) while the handle
              // was still cached: drop it eagerly so this turn spawns a fresh
              // harness and reattaches instead of failing on a dead process.
              logFor("chat-hub").info({
                event: "connection.dead",
                workspaceId,
              });
              yield* recycleConnection(workspaceId);
            }
            const sessionInfo = yield* Effect.orDie(
              historyStore.getWorkspaceSession(workspaceId)
            );
            const targetHarnessId = harnesses.normalize(
              harnessByWorkspace.get(workspaceId) ?? sessionInfo?.harnessId
            );
            const savedHarnessSession = yield* Effect.orDie(
              historyStore.getWorkspaceHarnessSession(
                workspaceId,
                targetHarnessId
              )
            );
            const skipUnconfirmedSession =
              savedHarnessSession !== null &&
              savedHarnessSession.handoffPending &&
              savedHarnessSession.lastSeenTurnSeq === 0;
            const savedSessionId = skipUnconfirmedSession
              ? null
              : sessionInfo?.harnessSessionId;
            const permissionMode = permissionModeFor(workspaceId);
            const workspaceRow = yield* Effect.orDie(
              historyStore.getWorkspaceRow(workspaceId)
            );
            const activePolicy = resolvePreToolUseRole(
              workspaceRow,
              activeTurns.get(workspaceId)?.missionStep
            );
            // `--dangerously-skip-permissions` is decided at spawn time only:
            // suppress bypass flags during read-only Specify & Verify turns so
            // server-side permission guards stay enforceable, while allowing
            // `full_access` in-process for Build & Conflict Recovery.
            const spawnPermissionMode =
              (activePolicy === "specify" || activePolicy === "verify") &&
              permissionMode === "full_access"
                ? "ask"
                : permissionMode;
            const launched = harnesses.launch({
              harnessId: targetHarnessId,
              permissionMode: spawnPermissionMode,
            });
            harnessByWorkspace.set(workspaceId, launched.harnessId);
            const mcpServers =
              options.mcpServersFor?.(workspaceId, sessionInfo?.cwd) ?? [];
            yield* broadcast({
              type: "workspace.harnessPhase",
              workspaceId,
              harnessId: launched.harnessId,
              phase: "starting",
            });
            logFor("chat-hub").info({
              event: "harness.spawn",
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
            const workspaceCwd = sessionInfo?.cwd;
            const generation = (connectionGenerationCounter += 1);
            const connection = yield* connect({
              command: harnessCommand(launched.spec),
              cwd: workspaceCwd,
              savedSessionId,
              dialect: launched.dialect,
              mcpServers,
              // A bypass harness mode answers no `session/request_permission`,
              // which would make the phase and `codedb` guards unenforceable:
              // only an explicit `full_access` choice keeps bypass on.
              downgradeBypassMode: permissionMode !== "full_access",
              ...(options.startupTimeoutMs === undefined
                ? {}
                : { startupTimeoutMs: options.startupTimeoutMs }),
              ...(options.sessionLoadReplayIdleGapMs === undefined
                ? {}
                : {
                    sessionLoadReplayIdleGapMs:
                      options.sessionLoadReplayIdleGapMs,
                  }),
              ...(options.promptInactivityTimeoutMs === undefined
                ? {}
                : {
                    promptInactivityTimeoutMs:
                      options.promptInactivityTimeoutMs,
                  }),
              // A provisional (replay-idle) `session/load` win may be followed
              // by the real response carrying `configOptions`: adopt them
              // live, exactly like a freshly opened session.
              onLateConfigOptions: (configOptions) =>
                Effect.gen(function* onLateConfigOptions() {
                  yield* Effect.orDie(
                    historyStore.setHarnessCatalog({
                      configOptions,
                      harnessId: harnessIdFor(workspaceId),
                    })
                  );
                  yield* applyConfigOptions(workspaceId, configOptions);
                }),
              onAttachChange: (attaching) => {
                if (attaching) {
                  reattachingWorkspaces.add(workspaceId);
                } else {
                  reattachingWorkspaces.delete(workspaceId);
                }
              },
              onExit: (info) =>
                // Forked onto the hub scope: the exiting fiber lives in this
                // connection's own scope, which `recycleConnection` closes —
                // running the recycle inline would interrupt the caller.
                Effect.forkIn(hubScope)(
                  Effect.gen(function* onExit() {
                    const current = connections.get(workspaceId);
                    if (
                      current === undefined ||
                      current.generation !== generation
                    ) {
                      // A replacement connection already took over.
                      return;
                    }
                    logFor("chat-hub").info({
                      event: "connection.exit",
                      workspaceId,
                      exitCode: info.exitCode,
                      message: info.message,
                    });
                    yield* cancelPendingPermissions(workspaceId);
                    const held = postSettleHolds.get(workspaceId);
                    if (held !== undefined) {
                      const running = runningBackgroundTools.get(workspaceId);
                      const hadRunningBg =
                        running !== undefined && running.size > 0;
                      if (hadRunningBg) {
                        yield* Effect.orDie(
                          historyStore.recordInterruptedBackgroundWork({
                            workspaceId,
                            entries: [...running.values()].map((title) => ({
                              title,
                              reason: "interrupted" as const,
                            })),
                          })
                        );
                      }
                      yield* endTurn(
                        workspaceId,
                        held.turnId,
                        hadRunningBg ? "interrupted" : "completed"
                      ).pipe(
                        Effect.provideService(
                          ChildProcessSpawner.ChildProcessSpawner,
                          spawner
                        )
                      );
                      yield* recycleConnection(workspaceId);
                      return;
                    }
                    const idle =
                      !activeTurns.has(workspaceId) &&
                      !unwindingByWorkspace.has(workspaceId) &&
                      !steeringTurns.has(workspaceId);
                    if (idle) {
                      // Silent recycle: the SQLite `harnessSessionId` is kept
                      // and no `server.error` is emitted, so the next turn
                      // transparently respawns and reattaches
                      // (`session/resume` / `session/load`, SQLite handoff
                      // fallback).
                      yield* recycleConnection(workspaceId);
                    }
                    // Busy: `runTurn`'s failure path settles the turn and
                    // recycles; only the unclaimed permissions needed
                    // cancelling here.
                  })
                ).pipe(Effect.asVoid),
              onNotification: (notification) =>
                handleNotification(
                  workspaceId,
                  notification.method,
                  notification.params
                ),
              onRequest: (method, params) =>
                Effect.gen(function* onRequest() {
                  if (method === "elicitation/create") {
                    return yield* handleElicitationRequest(workspaceId, params);
                  }
                  if (method !== "session/request_permission") {
                    return {};
                  }
                  const active =
                    activeTurns.get(workspaceId) ??
                    (yield* maybeOpenContinuationTurn(
                      workspaceId,
                      params,
                      "request_permission"
                    ));
                  if (active === undefined) {
                    return { outcome: { outcome: "cancelled" } };
                  }
                  notePostSettleActivity(workspaceId);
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
                  const knownTool = toolCallId
                    ? active.toolCalls.get(toolCallId)
                    : undefined;
                  const resolvedTitle =
                    p.toolCall?.title && p.toolCall.title.length > 0
                      ? p.toolCall.title
                      : knownTool?.title && knownTool.title.length > 0
                        ? knownTool.title
                        : "Permission requested";
                  const [location, workspaceRow] = yield* Effect.orDie(
                    Effect.all([
                      historyStore.getWorkspaceLocation(workspaceId),
                      historyStore.getWorkspaceRow(workspaceId),
                    ])
                  );
                  if (
                    toolCallId.startsWith("interaction_") ||
                    knownTool?.toolName?.toLowerCase() === "ask_question"
                  ) {
                    logFor("chat-hub").info({
                      event: "permission.auto_rejected",
                      reason: "banned_question_tool",
                      toolCallId,
                      workspaceId,
                    });
                    return buildPermissionRejectOutcome(p.options ?? []);
                  }
                  const policyMode = resolvePreToolUseRole(
                    workspaceRow,
                    active.missionStep
                  );
                  const isFullAccess =
                    permissionModeFor(workspaceId) === "full_access";
                  const phaseGuard =
                    location === null
                      ? { allowAutoApprove: true }
                      : evaluatePhasePermission({
                          codedbActive:
                            !isFullAccess &&
                            codedbActiveFor(workspaceId, location.cwd),
                          cwd: location.cwd,
                          knownRawInput: knownTool?.rawInput,
                          missionSlug:
                            workspaceRow === null
                              ? undefined
                              : missionSlugFromId(workspaceRow.id),
                          params,
                          policyMode,
                          projectRoot: location.cwd,
                          title: resolvedTitle,
                          toolKind: knownTool?.toolKind,
                          toolName: knownTool?.toolName,
                        });
                  if (phaseGuard.reject === true) {
                    logFor("chat-hub").info({
                      event: "permission.auto_rejected",
                      policyMode,
                      toolCallId,
                      workspaceId,
                    });
                    return buildPermissionRejectOutcome(p.options ?? []);
                  }
                  // Full access auto-approves standard permission frames on the
                  // server, except Plan / Specify mutations guarded by lifecycle policy.
                  if (isFullAccess && phaseGuard.allowAutoApprove) {
                    const autoOption =
                      permissionOptions.find((o) =>
                        o.optionId.includes("always")
                      ) ??
                      permissionOptions.find((o) =>
                        o.optionId.includes("allow")
                      ) ??
                      permissionOptions[0];
                    logFor("chat-hub").info({
                      event: "permission.auto_approved",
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
                  const permissionId = randomUUID();
                  const warning =
                    extractSecurityWarning(params) ?? phaseGuard.warning;
                  const permissionPayload: Extract<
                    BlockPayload,
                    { kind: "permission" }
                  > = {
                    kind: "permission",
                    toolCallId: toolCallId || permissionId,
                    title: resolvedTitle,
                    options: permissionOptions,
                    ...(warning === undefined ? {} : { warning }),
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
                  // An unanswered permission pins the workspace: stop any
                  // pending idle eviction while we wait for approval.
                  yield* cancelIdleEviction(workspaceId);
                  logFor("chat-hub").info({
                    event: "permission.request",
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
                  notePostSettleActivity(workspaceId);
                  return reply;
                }),
            }).pipe(
              Scope.provide(scope),
              Effect.catchTag("AcpConnectionError", (error) =>
                Effect.gen(function* connection() {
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
              generation,
              supportsNativeRestore: false,
              sessionId: undefined,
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
          Effect.gen(function* recycleConnection() {
            yield* cancelIdleEviction(workspaceId);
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
            runningBackgroundTools.delete(workspaceId);
            postSettleHolds.delete(workspaceId);
            yield* interruptPostSettleFiber(workspaceId);
            if (scope !== undefined) {
              yield* Effect.ignore(Scope.close(scope, Exit.void));
            }
            logFor("chat-hub").info({
              event: "connection.recycled",
              workspaceId,
            });
          });

        /**
         * Stops any pending idle-eviction timer for a workspace (turn start,
         * steering, permission request, config change, recycle). The
         * generation counter is cleared so a timer that already fired becomes
         * a no-op; the fiber itself is interrupted unless it is the caller
         * (an eviction fiber recycling its own connection).
         */
        const cancelIdleEviction = (workspaceId: string): Effect.Effect<void> =>
          Effect.gen(function* cancelIdleEviction() {
            yield* interruptTrackedFiber(idleEvictionFibers, workspaceId);
            idleGeneration.delete(workspaceId);
            pinnedSinceMs.delete(workspaceId);
          });

        /** Idle TTL for the workspace's live connection (capability-aware). */
        const idleTimeoutFor = (workspaceId: string): number => {
          const live = connections.get(workspaceId);
          return live !== undefined && live.supportsNativeRestore
            ? idleTimeoutMs
            : noResumeIdleTimeoutMs;
        };

        /**
         * Arms the eviction timer: after `delayMs`, `evictIfStillIdle` runs
         * under `generation` so reschedules/cancels invalidate stale timers.
         */
        const armIdleEviction = (
          workspaceId: string,
          generation: number,
          delayMs: number
        ): Effect.Effect<void> =>
          Effect.gen(function* armIdleEviction() {
            const fiber = yield* Effect.sleep(Duration.millis(delayMs)).pipe(
              Effect.andThen(evictIfStillIdle(workspaceId, generation)),
              Effect.forkIn(hubScope)
            );
            idleEvictionFibers.set(workspaceId, fiber);
          });

        /**
         * Timer-expiry check: evicts the workspace's subprocess when it is
         * genuinely idle, or reschedules while it is pinned by in-flight work
         * (bounded by `maxIdlePinMs`). Eviction recycles the connection
         * WITHOUT clearing the SQLite `harnessSessionId`, so the next turn
         * respawns and natively reattaches.
         */
        const evictIfStillIdle = (
          workspaceId: string,
          generation: number
        ): Effect.Effect<void> =>
          Effect.gen(function* evictIfStillIdle() {
            // This fiber is the registered timer: drop the registration
            // first so the recycle below never interrupts itself.
            idleEvictionFibers.delete(workspaceId);
            if (idleGeneration.get(workspaceId) !== generation) {
              return;
            }
            if (connections.get(workspaceId) === undefined) {
              return;
            }
            const pinned =
              activeTurns.has(workspaceId) ||
              unwindingByWorkspace.has(workspaceId) ||
              steeringTurns.has(workspaceId) ||
              hasUnclaimedPendingPermission(workspaceId) ||
              hasPendingBackgroundWork?.(workspaceId) === true;
            const evict = (): Effect.Effect<void> =>
              Effect.gen(function* evict() {
                idleGeneration.delete(workspaceId);
                pinnedSinceMs.delete(workspaceId);
                logFor("chat-hub").info({
                  event: "idle.evict",
                  workspaceId,
                  generation,
                });
                yield* recycleConnection(workspaceId);
              });
            if (!pinned) {
              yield* evict();
              return;
            }
            const now = Date.now();
            const since = pinnedSinceMs.get(workspaceId);
            if (since === undefined) {
              pinnedSinceMs.set(workspaceId, now);
            }
            const pinElapsedMs = now - (since ?? now);
            if (pinElapsedMs >= maxIdlePinMs) {
              logFor("chat-hub").info({
                event: "idle.evict.pin_budget_expired",
                workspaceId,
                pinElapsedMs,
              });
              yield* evict();
              return;
            }
            // Pinned but within the pin budget: reschedule a recheck.
            const recheckMs = Math.max(
              Math.min(
                idleTimeoutFor(workspaceId),
                maxIdlePinMs - pinElapsedMs
              ),
              1
            );
            yield* armIdleEviction(workspaceId, generation, recheckMs);
          });

        /**
         * (Re)schedules the idle eviction timer for a live connection:
         * called when a turn goes idle, after a session opens, and after a
         * live `workspace.setConfig`.
         */
        const scheduleIdleEviction = (
          workspaceId: string
        ): Effect.Effect<void> =>
          Effect.gen(function* scheduleIdleEviction() {
            yield* cancelIdleEviction(workspaceId);
            if (connections.get(workspaceId) === undefined) {
              return;
            }
            const generation = (idleGenerationCounter += 1);
            idleGeneration.set(workspaceId, generation);
            yield* armIdleEviction(
              workspaceId,
              generation,
              idleTimeoutFor(workspaceId)
            );
          });
        // -----------------------------------------------------------------
        // Phase 5: post-settle continuation & background work awareness.
        // -----------------------------------------------------------------

        /**
         * Tracks background tools/subagents per workspace. A `tool_call` /
         * `tool_call_update` frame matching the dialect's
         * `isBackgroundToolCall`, or one whose toolCallId is already tracked,
         * is kept (with its latest title) while non-terminal and dropped
         * once it reaches a terminal state. Runs even outside a turn so
         * post-settle frames keep the tracking (and the reaper pin) accurate.
         */
        const trackBackgroundTool = (
          workspaceId: string,
          update: AcpUpdateFrame
        ): void => {
          const { toolCallId } = update;
          if (toolCallId === undefined || toolCallId.length === 0) {
            return;
          }
          const tracked = runningBackgroundTools.get(workspaceId);
          const isBackground =
            tracked?.has(toolCallId) === true ||
            dialectForWorkspace(workspaceId).isBackgroundToolCall?.(
              update as unknown as AcpFrameRecord
            ) === true;
          if (!isBackground) {
            return;
          }
          const { status } = update;
          if (status !== undefined && TOOL_CALL_TERMINAL_STATUSES.has(status)) {
            tracked?.delete(toolCallId);
            return;
          }
          let running = runningBackgroundTools.get(workspaceId);
          if (running === undefined) {
            running = new Map<string, string>();
            runningBackgroundTools.set(workspaceId, running);
          }
          const title =
            update.title !== undefined && update.title.length > 0
              ? update.title
              : (running.get(toolCallId) ?? toolCallId);
          running.set(toolCallId, title);
        };

        /** Interrupts the workspace's post-settle hold fiber (never itself). */
        const interruptPostSettleFiber = (
          workspaceId: string
        ): Effect.Effect<void> =>
          interruptTrackedFiber(postSettleFibers, workspaceId);

        /** Clears the post-settle hold when `turnId` settles (any path). */
        const clearPostSettleHoldForTurn = (
          workspaceId: string,
          turnId: string
        ): Effect.Effect<void> =>
          Effect.gen(function* clearPostSettleHoldForTurn() {
            const hold = postSettleHolds.get(workspaceId);
            if (hold === undefined || hold.turnId !== turnId) {
              return;
            }
            postSettleHolds.delete(workspaceId);
            yield* interruptPostSettleFiber(workspaceId);
          });

        /**
         * Hold fiber body: finalizes the held turn once no background tools
         * or unclaimed permissions remain and the quiet debounce elapsed,
         * or when the hold timeout expires. Exits silently when the turn
         * settled elsewhere (`chat.cancel`, recycle, replacement turn).
         */
        const settlePostSettleWhenQuiet = (
          workspaceId: string,
          turnId: string
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* settlePostSettleWhenQuiet() {
            const hold = postSettleHolds.get(workspaceId);
            if (hold === undefined || hold.turnId !== turnId) {
              return;
            }
            const deadline = Date.now() + hold.holdTimeoutMs;
            for (;;) {
              const current = postSettleHolds.get(workspaceId);
              if (current === undefined || current.turnId !== turnId) {
                return;
              }
              const active = activeTurns.get(workspaceId);
              if (active === undefined || active.turnId !== turnId) {
                return;
              }
              const running =
                runningBackgroundTools.get(workspaceId)?.size ?? 0;
              if (
                running === 0 &&
                !hasUnclaimedPendingPermission(workspaceId)
              ) {
                const quietElapsedMs = Date.now() - current.lastActivityAt;
                if (quietElapsedMs >= current.quietDebounceMs) {
                  logFor("chat-hub").info({
                    event: "post_settle.finalize",
                    workspaceId,
                    turnId,
                  });
                  yield* endTurn(workspaceId, turnId, "completed");
                  return;
                }
                yield* Effect.sleep(
                  Duration.millis(
                    Math.max(
                      1,
                      Math.min(
                        current.quietDebounceMs - quietElapsedMs,
                        deadline - Date.now()
                      )
                    )
                  )
                );
                continue;
              }
              if (Date.now() >= deadline) {
                logFor("chat-hub").info({
                  event: "post_settle.hold_timeout",
                  workspaceId,
                  turnId,
                });
                yield* endTurn(workspaceId, turnId, "completed");
                return;
              }
              yield* Effect.sleep(
                Duration.millis(
                  Math.min(100, Math.max(1, deadline - Date.now()))
                )
              );
            }
          });

        /**
         * Opens (or joins) the post-settle hold for a turn: the turn stays
         * active — frames keep flowing into it, the idle reaper stays pinned —
         * until background work finishes and the quiet debounce elapsed, or
         * the hold timeout expires.
         */
        const beginPostSettleHold = (
          workspaceId: string,
          turnId: string,
          kind: PostSettleHold["kind"]
        ): Effect.Effect<void> =>
          Effect.gen(function* beginPostSettleHold() {
            const previous = postSettleHolds.get(workspaceId);
            if (previous !== undefined) {
              postSettleHolds.delete(workspaceId);
              yield* interruptPostSettleFiber(workspaceId);
            }
            const dialect = dialectForWorkspace(workspaceId);
            const holdTimeoutMs =
              options.postSettleHoldTimeoutMs ??
              dialect.postSettleHoldTimeoutMs ??
              DEFAULT_POST_SETTLE_HOLD_TIMEOUT_MS;
            postSettleHolds.set(workspaceId, {
              turnId,
              kind,
              holdTimeoutMs,
              quietDebounceMs: postSettleQuietDebounceMs,
              lastActivityAt: Date.now(),
            });
            // The hold pins the workspace: no idle eviction while held.
            yield* cancelIdleEviction(workspaceId);
            const fiber = yield* settlePostSettleWhenQuiet(
              workspaceId,
              turnId
            ).pipe(
              Effect.provideService(
                ChildProcessSpawner.ChildProcessSpawner,
                spawner
              ),
              Effect.forkIn(hubScope)
            );
            postSettleFibers.set(workspaceId, fiber);
            logFor("chat-hub").info({
              event: "post_settle.hold",
              workspaceId,
              turnId,
              kind,
              holdTimeoutMs,
            });
          });

        /**
         * Phase 5 post-settle continuation: when an unsolicited frame for the
         * live connection's active session arrives while no turn is active
         * (and nothing is unwinding/reattaching/recycling), open a
         * continuation turn so the frames are persisted and broadcast instead
         * of dropped. Returns the turn to flow the frame into, or undefined.
         */
        const maybeOpenContinuationTurn = (
          workspaceId: string,
          params: unknown,
          trigger: string
        ): Effect.Effect<ActiveTurn | undefined> =>
          Effect.gen(function* maybeOpenContinuationTurn() {
            const dialect = dialectForWorkspace(workspaceId);
            if (dialect.enablePostSettleContinuation !== true) {
              return;
            }
            if (
              trigger !== "agent_message_chunk" &&
              trigger !== "tool_call" &&
              trigger !== "tool_call_update" &&
              trigger !== "request_permission"
            ) {
              return;
            }
            const live = connections.get(workspaceId);
            if (live === undefined || !live.connection.isAlive()) {
              return;
            }
            if (
              unwindingByWorkspace.has(workspaceId) ||
              reattachingWorkspaces.has(workspaceId)
            ) {
              return;
            }
            const frameSessionId = (
              params as { sessionId?: unknown } | undefined
            )?.sessionId;
            if (
              live.sessionId !== undefined &&
              typeof frameSessionId === "string" &&
              frameSessionId !== live.sessionId
            ) {
              return;
            }
            const existing = activeTurns.get(workspaceId);
            if (existing !== undefined) {
              return existing;
            }
            yield* cancelIdleEviction(workspaceId);
            const created = yield* Effect.orDie(
              historyStore.createTurn(
                workspaceId,
                POST_SETTLE_CONTINUATION_TEXT
              )
            );
            yield* Effect.orDie(
              historyStore.markTurnDispatched(created.turnId)
            );
            const active: ActiveTurn = {
              turnId: created.turnId,
              transcript: "",
              cancelRequested: false,
              absorbCompaction: false,
              compactionNoticeWritten: false,
              openBlocks: new Map(),
              toolCalls: new Map(),
            };
            activeTurns.set(workspaceId, active);
            logFor("chat-hub").info({
              event: "post_settle.continuation",
              workspaceId,
              turnId: created.turnId,
              trigger,
            });
            yield* broadcast({
              type: "turn.ack",
              workspaceId,
              turnId: created.turnId,
              seq: created.turnSeq,
              userBlockId: created.userBlockId,
              timestamp: created.createdAt,
              userText: POST_SETTLE_CONTINUATION_TEXT,
            });
            yield* broadcast({
              type: "workspace.status",
              workspaceId,
              status: "streaming",
            });
            // No `session/prompt` backs this turn, so no unwind deferred is
            // registered; the hold finalizes it once things go quiet.
            yield* beginPostSettleHold(
              workspaceId,
              created.turnId,
              "continuation"
            );
            return active;
          });
        const emitQueueUpdated = (workspaceId: string): Effect.Effect<void> =>
          Effect.gen(function* emitQueueUpdated() {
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
          Effect.gen(function* applyConfigOptions() {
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
          Effect.gen(function* applyPermissionMode() {
            const previous = permissionModeFor(workspaceId);
            permissionModeByWorkspace.set(workspaceId, mode);
            if (previous === mode) {
              return;
            }
            logFor("chat-hub").info({
              event: "permission_mode",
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
          Effect.gen(function* persistSelection() {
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
          Effect.gen(function* emitWorkspaceConfigSnapshot() {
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
                ...(prefs?.modelId == null ? {} : { modelId: prefs.modelId }),
                ...(prefs?.thinkingLevel == null
                  ? {}
                  : { thinkingLevel: prefs.thinkingLevel }),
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
          Effect.gen(function* applySessionConfigOptions() {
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
          Effect.gen(function* applyRoleConfig() {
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
          Effect.gen(function* handleConfigOptionUpdate() {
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
          Effect.gen(function* writeCompactionNotice() {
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
          Effect.gen(function* emitInterruptedSummary() {
            const turns = yield* Effect.orDie(
              historyStore.listInterruptedWorkspaces()
            );
            const parkedReviews = orchestrationStore.parkedReviewWorkspaces();
            const parkedIds = new Set(
              parkedReviews.map((review) => review.workspaceId)
            );
            const workspaces = [
              ...turns.filter((turn) => !parkedIds.has(turn.workspaceId)),
              ...parkedReviews,
            ].filter((workspace) => !activeTurns.has(workspace.workspaceId));
            if (workspaces.length > 0) {
              logFor("chat-hub").info({
                event: "interrupted.summary",
                workspaceIds: workspaces.map((w) => w.workspaceId),
              });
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
          logFor("chat-hub").info({
            event: "steer.promoted",
            workspaceId,
            turnId: steeredTurnId,
          });
          return true;
        };

        const signalUnwind = (
          workspaceId: string,
          turnId: string
        ): Effect.Effect<void> =>
          Effect.gen(function* signalUnwind() {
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

        /**
         * Phase 2 `DagScheduler`, instantiated once the Mission helpers it
         * calls back into exist (see the Mission section below). `endTurn` only
         * runs after layer construction, so it is always populated by the time
         * a worker turn settles.
         */
        let dagScheduler: DagScheduler | null = null;

        /**
         * **Contract Freeze** watchdog: a Leader turn that ends without
         * `launch_workers` leaves a **Max Parallel** Mission parked in `build`
         * with no orchestration run, so wake it exactly once with the
         * `launch_workers` contract instead of stalling silently.
         */
        const nudgeStalledContractFreeze = (
          workspaceId: string
        ): Effect.Effect<boolean> =>
          Effect.gen(function* nudgeStalledContractFreeze() {
            if (maxBuildNudged.has(workspaceId)) {
              return false;
            }
            const row = yield* Effect.orDie(
              historyStore.getWorkspaceRow(workspaceId)
            );
            if (
              row === null ||
              row.kind !== "mission" ||
              row.phase !== "build" ||
              row.status !== "in_progress" ||
              orchestrationStore.getActiveRun(workspaceId) !== null
            ) {
              return false;
            }
            const pending = yield* Effect.orDie(
              historyStore.getPendingMaxBuild(workspaceId)
            );
            if (pending === null) {
              return false;
            }
            maxBuildNudged.add(workspaceId);
            const project = yield* Effect.orDie(
              historyStore.getProjectById(row.projectId)
            );
            yield* startMissionTurn(
              workspaceId,
              buildContractFreezeNudgePrompt(
                missionPromptContext(
                  row,
                  row.baseBranch ?? project?.defaultBranch ?? "main"
                )
              )
            );
            return true;
          });

        const settleTurn = (
          workspaceId: string,
          turnId: string,
          status: "completed" | "interrupted" | "cancelled" | "error"
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* settleTurn() {
            // Phase 5: settling the turn releases its post-settle hold (the
            // hold fiber may be the caller, so it never interrupts itself).
            yield* clearPostSettleHoldForTurn(workspaceId, turnId);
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
            yield* cancelPendingPermissions(workspaceId);
            yield* Effect.orDie(historyStore.completeTurn(turnId, status));
            const transcript = active?.transcript ?? "";
            const missionStep = active?.missionStep;
            activeTurns.delete(workspaceId);
            // Turn-scoped bookkeeping: the next turn must not inherit this one.s
            // announcements, and its receipts cannot outlive the calls they guard.
            leaderToolCalls.clear(workspaceId);
            orchestrationStore.pruneReceiptsForScope(workspaceId);
            logFor("chat-hub").info({
              event: "turn.end",
              workspaceId,
              turnId,
              status,
            });
            yield* broadcast({
              type: "workspace.harnessPhase",
              workspaceId,
              harnessId: harnessByWorkspace.get(workspaceId) ?? "vibe-acp",
              phase: null,
            });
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
            // The workspace just went idle: arm the bounded idle eviction
            // timer (a follow-up turn, steering, or permission request
            // cancels it again).
            yield* scheduleIdleEviction(workspaceId);
            // A queued worker prompt continues the conversation in a fresh
            // turn: this settle is not a missing report, so the turn-stop
            // heuristic must not fail the attempt over it.
            const queuedWorkerPrompt =
              dagScheduler?.isWorkerWorkspace(workspaceId) === true
                ? workerPromptQueue.dequeue(workspaceId)
                : null;
            // Phase 2 turn-stop heuristic: a worker turn that settled without
            // `complete_task` or `message_leader` never reported, so the
            // scheduler retries it or trips the circuit breaker. A completed,
            // parked, or cancelled attempt, a cancel that an immediate steer
            // caused, or a delivered queued prompt makes this a no-op.
            const userCancelled = userCancels.delete(workspaceId);
            if (
              queuedWorkerPrompt === null &&
              dagScheduler?.isWorkerWorkspace(workspaceId) === true &&
              !steerCancels.delete(workspaceId)
            ) {
              if (userCancelled) {
                yield* dagScheduler.handleUserCancelledWorkerTurn(workspaceId);
              } else {
                yield* dagScheduler.handleWorkerTurnEndedWithoutCompletion(
                  workspaceId,
                  status === "completed"
                    ? undefined
                    : `worker turn ended with status "${status}"`
                );
              }
            }
            if (queuedWorkerPrompt !== null) {
              logFor("chat-hub").info({
                event: "worker.prompt.delivered",
                workspaceId,
              });
              yield* Effect.forkIn(hubScope)(
                startTurn(workspaceId, queuedWorkerPrompt)
              );
            }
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
              if (pendingVerifies.delete(workspaceId)) {
                yield* Effect.orDie(
                  historyStore.updateMissionRow({
                    phase: "build",
                    workspaceId,
                  })
                );
              }
              if (missionStep === "verify") {
                return;
              }
              // An errored, cancelled or interrupted turn is exactly what a
              // crashed harness leaves behind, so it must still drain the wake
              // queue: leaving the briefs there is how escalations were lost.
              yield* deliverQueuedLeaderWake(workspaceId);
              return;
            }
            if (pendingVerifies.delete(workspaceId)) {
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
                yield* Effect.ignore(launchVerifyTurn(row, project));
                return;
              }
            }
            // A Mission verify turn owns what happens next: advance to
            // In Review, or loop the findings back into a build turn.
            if (missionStep === "verify") {
              yield* finishVerifyTurn(workspaceId, transcript);
              return;
            }
            // Contract Freeze watchdog: the Leader's turn ended without
            // `launch_workers`, so give it one wake-up before the queue drain.
            if (yield* nudgeStalledContractFreeze(workspaceId)) {
              return;
            }
            // Auto-drain: the next queued follow-up becomes the next turn.
            // Cancelled / interrupted / errored turns leave the queue paused.
            const head = yield* Effect.orDie(
              historyStore.takeQueuedMessage(workspaceId)
            );
            if (head === null) {
              // No queued user follow-up: a Leader wake brief that arrived
              // during this turn takes over as the next turn.
              yield* deliverQueuedLeaderWake(workspaceId);
              return;
            }
            yield* emitQueueUpdated(workspaceId);
            yield* Effect.forkIn(hubScope)(startTurn(workspaceId, head.text));
          });

        const endTurn = (
          workspaceId: string,
          turnId: string,
          status: "completed" | "interrupted" | "cancelled" | "error"
        ) =>
          Effect.suspend(() => {
            const settle = settleTurn(workspaceId, turnId, status);
            if (activeTurns.get(workspaceId)?.missionStep !== "verify") {
              return settle;
            }
            return reviewTurnLock.withLock(
              workspaceId,
              Effect.gen(function* settleReview() {
                if (activeTurns.get(workspaceId)?.turnId !== turnId) {
                  return;
                }
                yield* settle;
                if (status === "error" || status === "interrupted") {
                  yield* recycleConnection(workspaceId);
                  const row = yield* Effect.orDie(
                    historyStore.getWorkspaceRow(workspaceId)
                  );
                  if (row !== null) {
                    yield* broadcastMissionOrchestration(row);
                  }
                  yield* emitInterruptedSummary();
                }
              })
            );
          });

        const emitDeferredSwitchNotice = (
          workspaceId: string,
          targetTurnId: string,
          harnessId: string
        ): Effect.Effect<void> =>
          Effect.gen(function* emitDeferredSwitchNotice() {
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
            logFor("chat-hub").info({
              event: "harness.switched",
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

        interface AttemptHandoffCache {
          computed: boolean;
          full: string | null;
          delta: string | null;
        }

        const resolveTurnHandoff = (input: {
          readonly workspaceId: string;
          readonly turnId: string;
          readonly harnessId: AcpHarnessId;
          readonly alreadyOpened: boolean;
          readonly suppressHandoff: boolean;
          readonly handoffCache?: AttemptHandoffCache | undefined;
        }): Effect.Effect<{
          readonly full: string | null;
          readonly delta: string | null;
        }> =>
          Effect.gen(function* resolveTurnHandoff() {
            if (input.alreadyOpened || input.suppressHandoff) {
              return { full: null, delta: null };
            }
            if (input.handoffCache?.computed) {
              return {
                full: input.handoffCache.full,
                delta: input.handoffCache.delta,
              };
            }
            const saved = yield* Effect.orDie(
              historyStore.getWorkspaceHarnessSession(
                input.workspaceId,
                input.harnessId
              )
            );
            const full = yield* Effect.orDie(
              historyStore.buildHandoffSummary(input.workspaceId, input.turnId)
            );
            const delta =
              saved !== null && saved.lastSeenTurnSeq > 0
                ? yield* Effect.orDie(
                    historyStore.buildHandoffSummary(
                      input.workspaceId,
                      input.turnId,
                      {
                        afterSeq: saved.lastSeenTurnSeq,
                        includeBackgroundNote: false,
                      }
                    )
                  )
                : null;
            if (input.handoffCache !== undefined) {
              input.handoffCache.computed = true;
              input.handoffCache.full = full;
              input.handoffCache.delta = delta;
            }
            return { full, delta };
          });

        const resolveRoleDirective = (
          workspaceId: string
        ): Effect.Effect<string | null> =>
          Effect.gen(function* resolveRoleDirective() {
            const row = yield* Effect.orDie(
              historyStore.getWorkspaceRow(workspaceId)
            );
            if (row === null) {
              return null;
            }
            const project = yield* Effect.orDie(
              historyStore.getProjectById(row.projectId)
            );
            if (row.kind !== "plan") {
              return roleDirectiveForRow(row, project);
            }
            // A freshly spawned/restarted Plan session also needs to know what
            // recently completed Missions landed, so seed it from the same
            // digest store the outbound prompt injection reads.
            const recentProgress = yield* Effect.orDie(
              historyStore.listRecentPlanProgressUpdates(
                row.projectId,
                RECENT_PLAN_PROGRESS_LIMIT
              )
            );
            return roleDirectiveForRow(row, project, recentProgress);
          });

        /**
         * One prompt attempt on the workspace's live harness. Standing
         * instructions (the role directive and SQLite handoff) are handed to
         * `ensureSession`, so the dialect decides delivery:
         * `_meta.antigravity.systemPrompt.append` on `session/new` (`agy`) or a
         * first-turn prompt prefix (`vibe-acp` and resumed sessions).
         */
        const attemptTurn = (
          workspaceId: string,
          turnId: string,
          text: string,
          turnOptions?: {
            readonly suppressHandoff?: boolean | undefined;
            readonly suppressInlineDirective?: boolean | undefined;
            readonly handoffCache?: AttemptHandoffCache | undefined;
            readonly dispatchState?: { dispatched: boolean } | undefined;
          }
        ): Effect.Effect<
          { readonly stopReason: string },
          ChatHubError | AcpConnectionError,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* attemptTurn() {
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
            // A starting session is the natural moment to look for a newer
            // `codedb`. The check is debounced, single-flight, and never
            // awaited, so a download can't delay this turn's handshake.
            yield* Effect.sync(() => {
              void maybeCheckCodedbSoon();
            });
            const alreadyOpened = initializedSessions.has(workspaceId);
            const suppressHandoff = turnOptions?.suppressHandoff === true;
            const roleDirective =
              alreadyOpened || suppressHandoff
                ? null
                : yield* resolveRoleDirective(workspaceId);
            const { full: handoff, delta: reattachDelta } =
              yield* resolveTurnHandoff({
                workspaceId,
                turnId,
                harnessId,
                alreadyOpened,
                suppressHandoff,
                handoffCache: turnOptions?.handoffCache,
              });
            if (!alreadyOpened) {
              const sessionInfo = yield* Effect.orDie(
                historyStore.getWorkspaceSession(workspaceId)
              );
              const hasSavedSession =
                sessionInfo?.harnessSessionId !== undefined &&
                sessionInfo.harnessSessionId !== null;
              const hasMcp =
                (options.mcpServersFor?.(workspaceId, sessionInfo?.cwd)
                  ?.length ?? 0) > 0;
              yield* broadcast({
                type: "workspace.harnessPhase",
                workspaceId,
                harnessId,
                phase: hasSavedSession
                  ? "resume"
                  : hasMcp
                    ? "mcp"
                    : "connecting",
              });
            }
            const session = yield* connection.ensureSession({
              ...(roleDirective === null ? {} : { roleDirective }),
              ...(turnOptions?.suppressInlineDirective === true
                ? { suppressInlineDirective: true }
                : {}),
              ...(handoff === null ? {} : { instructions: handoff }),
              ...(reattachDelta === null
                ? {}
                : { reattachDeltaInstructions: reattachDelta }),
            });
            yield* Effect.orDie(
              historyStore.setTurnHarnessSession({
                turnId,
                harnessId,
                harnessSessionId: session.sessionId,
              })
            );
            // The fresh handshake tells us whether this harness can reattach
            // natively; that picks the idle TTL. Arm the eviction timer here
            // (session.opened) — it stays pinned while this turn runs and is
            // rescheduled by `endTurn` once the workspace goes idle.
            const liveConnection = connections.get(workspaceId);
            if (liveConnection !== undefined) {
              liveConnection.supportsNativeRestore =
                session.supportsNativeRestore;
              // Phase 5: post-settle continuation only accepts frames for
              // this session id.
              liveConnection.sessionId = session.sessionId;
            }
            yield* scheduleIdleEviction(workspaceId);

            const activeTurn = activeTurns.get(workspaceId);
            if (activeTurn !== undefined && activeTurn.absorbCompaction) {
              // From here on, compaction-time `usage_update` frames are
              // suspect (dropped entirely when the dialect marks them stale).
              timelineFor(workspaceId).beginCompaction();
            }

            if (!alreadyOpened) {
              initializedSessions.add(workspaceId);
              const deliveredViaSessionOpen =
                session.kind === "new"
                  ? handoff !== null
                  : reattachDelta !== null;
              yield* Effect.orDie(
                historyStore.recordWorkspaceHarnessSessionOpened({
                  workspaceId,
                  harnessId,
                  harnessSessionId: session.sessionId,
                  handoffPending: !suppressHandoff && deliveredViaSessionOpen,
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
              logFor("chat-hub").info({
                event: "session.opened",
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
              const injectedText =
                session.kind === "new" ? handoff : reattachDelta;
              if (injectedText !== null) {
                logFor("chat-hub").info({
                  event: "handoff_injected",
                  workspaceId,
                  turnId,
                  harnessId,
                  delivery:
                    session.kind === "new"
                      ? harnesses.dialect(harnessId).instructionsDelivery
                      : "first-turn-prefix",
                  handoffLength: injectedText.length,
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
            if (turnOptions?.dispatchState !== undefined) {
              turnOptions.dispatchState.dispatched = true;
            }
            yield* Effect.orDie(historyStore.markTurnDispatched(turnId));
            unwindingByWorkspace.set(workspaceId, turnId);
            // Silent Plan progress: completed-Mission digests ride ONLY the
            // outbound prompt. They are marked delivered after dispatch, so a
            // pre-dispatch handshake retry re-reads and keeps them.
            const progressRow = yield* Effect.orDie(
              historyStore.getWorkspaceRow(workspaceId)
            );
            const progressUpdates =
              progressRow === null ||
              progressRow.kind !== "plan" ||
              text.trim().startsWith("/")
                ? []
                : yield* Effect.orDie(
                    historyStore.listUndeliveredPlanProgressUpdates(
                      progressRow.projectId
                    )
                  );
            const outboundText =
              progressUpdates.length === 0
                ? text
                : `${formatPlanProgressUpdateXml(progressUpdates)}\n\nCurrent user message:\n${text}`;
            if (progressUpdates.length > 0) {
              yield* Effect.orDie(
                historyStore.markPlanProgressUpdatesDelivered(
                  progressUpdates.map((update) => update.id),
                  turnId
                )
              );
            }
            return yield* connection.prompt(outboundText);
          });

        const runTurn = (
          workspaceId: string,
          turnId: string,
          text: string,
          turnOptions?: {
            readonly suppressHandoff?: boolean | undefined;
            readonly suppressInlineDirective?: boolean | undefined;
          }
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > => {
          const handoffCache: AttemptHandoffCache = {
            computed: false,
            delta: null,
            full: null,
          };
          const dispatchState = { dispatched: false };
          const attemptOptions = {
            ...turnOptions,
            handoffCache,
            dispatchState,
          };
          return Effect.matchEffect(
            attemptTurn(workspaceId, turnId, text, attemptOptions).pipe(
              // Phase 6: if the subprocess dies mid-handshake (before
              // `markTurnDispatched`), recycle once and retry cleanly without
              // surfacing a transient spawn/init error.
              Effect.catchIf(
                (error) =>
                  !dispatchState.dispatched &&
                  error._tag === "AcpConnectionError" &&
                  !mapHarnessError(dialectForWorkspace(workspaceId), {
                    message: error.message,
                    ...(error.code === undefined ? {} : { code: error.code }),
                  }).signInRequired &&
                  isPreDispatchConnectionExit(error.message),
                (error) =>
                  Effect.gen(function* runTurn() {
                    logFor("chat-hub").warn({
                      event: "handshake.retry",
                      workspaceId,
                      turnId,
                      error: error.message,
                    });
                    yield* recycleConnection(workspaceId, {
                      preserveTurnId: turnId,
                    });
                    return yield* attemptTurn(
                      workspaceId,
                      turnId,
                      text,
                      attemptOptions
                    );
                  })
              ),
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
                  Effect.gen(function* runTurn() {
                    logFor("chat-hub").warn({
                      event: "session.lost",
                      workspaceId,
                      turnId,
                    });
                    const harnessId = harnessIdFor(workspaceId);
                    yield* recycleConnection(workspaceId, {
                      preserveTurnId: turnId,
                    });
                    yield* Effect.orDie(
                      historyStore.clearWorkspaceHarnessSession(
                        workspaceId,
                        harnessId
                      )
                    );
                    yield* Effect.orDie(
                      historyStore.setWorkspaceSession({
                        workspaceId,
                        harnessId,
                        harnessSessionId: null,
                      })
                    );
                    return yield* attemptTurn(
                      workspaceId,
                      turnId,
                      text,
                      attemptOptions
                    );
                  })
              )
            ),
            {
              onFailure: (error: ChatHubError | AcpConnectionError) =>
                Effect.gen(function* onFailure() {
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
                  logFor("chat-hub").error({
                    event: "runTurn.failed",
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
                    if (stillActive.missionStep === "verify") {
                      return;
                    }
                  }
                  // The connection is in an unknown state after a failed
                  // prompt: drop it so the next turn spawns a fresh harness.
                  yield* recycleConnection(workspaceId);
                }),
              onSuccess: (result) =>
                Effect.gen(function* onSuccess() {
                  yield* signalUnwind(workspaceId, turnId);
                  const live = connections.get(workspaceId);
                  if (
                    live?.sessionId !== undefined &&
                    result.stopReason !== "cancelled"
                  ) {
                    yield* Effect.orDie(
                      historyStore.markWorkspaceHarnessSessionDelivered({
                        workspaceId,
                        harnessId: live.harnessId,
                        harnessSessionId: live.sessionId,
                        turnId,
                      })
                    );
                  }
                  const stillActive = activeTurns.get(workspaceId);
                  if (
                    stillActive === undefined ||
                    stillActive.turnId !== turnId
                  ) {
                    // Cancelled before the harness unwound: turn already
                    // recorded as cancelled, never overwritten to completed.
                    return;
                  }
                  const status =
                    result.stopReason === "cancelled"
                      ? "cancelled"
                      : "completed";
                  // Phase 5 deferred finalization: when the dialect defers
                  // for background work and tools/subagents still run, hold
                  // the turn open (frames keep flowing into it, the idle
                  // reaper stays pinned) until they finish + quiet debounce,
                  // the hold timeout expires, or `chat.cancel` interrupts.
                  if (
                    status === "completed" &&
                    dialectForWorkspace(workspaceId)
                      .deferFinalizeForBackgroundWork === true &&
                    (runningBackgroundTools.get(workspaceId)?.size ?? 0) > 0
                  ) {
                    yield* beginPostSettleHold(workspaceId, turnId, "deferred");
                    return;
                  }
                  yield* endTurn(workspaceId, turnId, status);
                }),
            }
          );
        };

        const startTurn = (
          workspaceId: string,
          text: string,
          turnOptions?: {
            readonly review?: ReviewTurnReservation | undefined;
            /** Mission lifecycle turns must not inherit build conversation. */
            readonly suppressHandoff?: boolean | undefined;
            /** Avoid double-printing when the turn prompt itself is the role brief. */
            readonly suppressInlineDirective?: boolean | undefined;
            /** Internal system context prepended to the harness prompt only (not stored in user_text). */
            readonly promptPrefix?: string | undefined;
          }
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* startTurn() {
            // A new turn pins the workspace: stop any pending idle eviction.
            yield* cancelIdleEviction(workspaceId);
            if (activeTurns.has(workspaceId)) {
              // A worker prompt that arrives mid-turn is queued and delivered
              // when the active turn ends; dropping it wedged the attempt in
              // `starting` forever because no later turn ever picked it up.
              if (dagScheduler?.isWorkerWorkspace(workspaceId) === true) {
                const queued = workerPromptQueue.enqueue(workspaceId, text);
                logFor("chat-hub").info({
                  event: "turn.queued",
                  workspaceId,
                  dropped: queued.dropped,
                  queued: queued.size,
                });
                if (queued.dropped > 0) {
                  yield* broadcast({
                    type: "server.error",
                    workspaceId,
                    message:
                      "worker prompt queue overflowed; the oldest prompt was dropped",
                  });
                }
                return;
              }
              // Internal wakes (leader wake packets, worker prompts) land here
              // when their workspace is mid-turn: without this line the drop
              // is invisible in server.log. A wake row stays `pending` on this
              // path, so the next drain redelivers it.
              const droppedWakeId = wakeDelivery.drop(workspaceId);
              logFor("chat-hub").info({
                event: "turn.dropped_active",
                workspaceId,
              });
              if (droppedWakeId !== undefined) {
                logFor("chat-hub").info({
                  event: "leader.wake.dropped",
                  wakeId: droppedWakeId,
                  workspaceId,
                });
              }
              yield* broadcast({
                type: "server.error",
                workspaceId,
                message: "workspace already has an active turn",
              });
              return;
            }
            // A replay never crosses a turn: drop the previous turn.s pending
            // call ids so a stale entry cannot hand this turn a receipted id.
            leaderToolCalls.clear(workspaceId);
            const created = yield* Effect.orDie(
              historyStore.createTurn(workspaceId, text, turnOptions?.review)
            );
            // Register the unwind signal before the turn becomes visible so a
            // cancel racing the prompt start still gets a watchdog target.
            const unwind = yield* Deferred.make<"unwound" | "recycled">();
            unwinds.set(created.turnId, unwind);
            logFor("chat-hub").info({
              event: "chat.send",
              workspaceId,
              turnId: created.turnId,
              seq: created.turnSeq,
            });
            if (dagScheduler?.isWorkerWorkspace(workspaceId) === true) {
              // A real turn exists for this worker now: its claimed attempt is
              // dispatched (a queued prompt only marks when it is delivered).
              dagScheduler.markWorkerDispatched(workspaceId);
            }
            // A wake brief is delivered when its turn exists — never when its
            // fiber was merely forked. Until this runs the row stays `pending`.
            const deliveredWakeId = wakeDelivery.confirm(workspaceId);
            if (deliveredWakeId !== undefined) {
              orchestrationStore.markWakeDelivered(deliveredWakeId);
              logFor("chat-hub").info({
                event: "leader.wake.delivered_row",
                wakeId: deliveredWakeId,
                workspaceId,
              });
            }
            activeTurns.set(workspaceId, {
              turnId: created.turnId,
              transcript: "",
              ...(turnOptions?.review === undefined
                ? {}
                : { missionStep: "verify" as const }),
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
            const harnessPrompt =
              turnOptions?.promptPrefix === undefined
                ? text
                : `${turnOptions.promptPrefix}\n\n${text}`;
            yield* Effect.forkIn(hubScope)(
              runTurn(workspaceId, created.turnId, harnessPrompt, turnOptions)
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
          Effect.gen(function* settleSteeringTurn() {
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
              type: "workspace.harnessPhase",
              workspaceId,
              harnessId: harnessByWorkspace.get(workspaceId) ?? "vibe-acp",
              phase: null,
            });
            yield* broadcast({
              type: "turn.end",
              workspaceId,
              turnId,
              seq: 0,
              status,
              timestamp: Date.now(),
            });
            logFor("chat-hub").info({
              event: "steer.end",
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
          Effect.gen(function* startSteeringTurn() {
            // Steering pins the workspace: stop any pending idle eviction.
            yield* cancelIdleEviction(workspaceId);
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
            logFor("chat-hub").info({
              event: "chat.steer.concurrent",
              workspaceId,
              turnId: created.turnId,
            });
            yield* Effect.forkIn(hubScope)(
              Effect.matchEffect(
                Effect.gen(function* startSteeringTurn() {
                  const connection = yield* getOrCreateConnection(workspaceId);
                  const session = yield* connection.ensureSession();
                  const live = connections.get(workspaceId);
                  if (live !== undefined) {
                    live.sessionId = session.sessionId;
                  }
                  yield* Effect.orDie(
                    historyStore.setTurnHarnessSession({
                      turnId: created.turnId,
                      harnessId: harnessIdFor(workspaceId),
                      harnessSessionId: session.sessionId,
                    })
                  );
                  yield* Effect.orDie(
                    historyStore.markTurnDispatched(created.turnId)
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
                    Effect.gen(function* onSuccess() {
                      const live = connections.get(workspaceId);
                      if (
                        live?.sessionId !== undefined &&
                        result.stopReason !== "cancelled"
                      ) {
                        yield* Effect.orDie(
                          historyStore.markWorkspaceHarnessSessionDelivered({
                            workspaceId,
                            harnessId: live.harnessId,
                            harnessSessionId: live.sessionId,
                            turnId: created.turnId,
                          })
                        );
                      }
                      yield* settleSteeringTurn(
                        workspaceId,
                        created.turnId,
                        result.stopReason === "cancelled"
                          ? "cancelled"
                          : "completed"
                      );
                    }),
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
          Effect.gen(function* awaitUnwindTurn() {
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
          Effect.gen(function* requestCancel() {
            const active = activeTurns.get(workspaceId);
            if (active === undefined || active.cancelRequested) {
              return null;
            }
            active.cancelRequested = true;
            const live = connections.get(workspaceId);
            if (live !== undefined) {
              yield* Effect.ignore(live.connection.cancel());
            }
            // Phase 5: `chat.cancel` interrupting still-running background
            // tools is recorded so the next handoff notes the cancelled work.
            const running = runningBackgroundTools.get(workspaceId);
            if (running !== undefined && running.size > 0) {
              yield* Effect.orDie(
                historyStore.recordInterruptedBackgroundWork({
                  workspaceId,
                  entries: [...running.values()].map((title) => ({
                    title,
                    reason: "cancelled" as const,
                  })),
                })
              );
              runningBackgroundTools.delete(workspaceId);
            }
            logFor("chat-hub").info({
              event: "chat.cancel",
              workspaceId,
              turnId: active.turnId,
            });
            yield* endTurn(workspaceId, active.turnId, "cancelled");
            // The watchdog watches only this turn's unwind, so a replacement
            // turn's prompt can never be cut short by it.
            yield* Effect.forkIn(hubScope)(
              Effect.gen(function* requestCancel() {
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
        // Approve to Build gate pauses before building, verify runs in a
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
          Effect.gen(function* requireWorkspaceRow() {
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
          Effect.gen(function* requireProject() {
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
          Effect.gen(function* requireMission() {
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

        const emitGateCheckpoint = (
          workspaceId: string,
          payload: Extract<BlockPayload, { kind: "notice" }>
        ): Effect.Effect<void> =>
          Effect.gen(function* emitGateCheckpoint() {
            const written = yield* Effect.orDie(
              historyStore.appendStandaloneNotice({
                workspaceId,
                payload,
              })
            );
            yield* broadcast({
              type: "acp.update",
              workspaceId,
              turnId: written.turnId,
              seq: written.seq,
              blockId: written.blockId,
              settled: true,
              payload,
            });
          });

        const applyMissionUpdate = (
          input: Parameters<typeof historyStore.updateMissionRow>[0]
        ): Effect.Effect<WorkspaceRowDto, MissionError> =>
          Effect.gen(function* applyMissionUpdate() {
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

        /**
         * Forks one Mission turn. A wake brief is registered with the delivery
         * handshake *before* the fork, so the row is marked delivered only once
         * `startTurn` really created a turn.
         */
        const startMissionTurn = (
          workspaceId: string,
          prompt: string,
          wake?: LeaderWakeRef | undefined
        ): Effect.Effect<void> => {
          if (wake !== undefined) {
            wakeDelivery.register(workspaceId, wake.wakeId);
          }
          return Effect.forkIn(hubScope)(
            withSpawner(
              startTurn(workspaceId, prompt, { suppressInlineDirective: true })
            )
          ).pipe(Effect.asVoid);
        };

        /**
         * Delivers the next Leader wake brief that arrived while the Leader
         * already had an active turn, plus any durable brief still `pending`.
         * A `failed` run still owes its briefs: its escalation asks for the
         * decision that revives the run. Only a `completed` or `cancelled`
         * run makes every queued brief stale.
         *
         * The drain runs on every turn end — including `error`, `cancelled` and
         * `interrupted` turns — because a crashed harness is exactly the state
         * that leaves briefs behind. It delivers at most `MAX_WAKES_PER_DRAIN`
         * per pass and reports the remainder instead of dropping it.
         */
        const deliverQueuedLeaderWake = (
          workspaceId: string
        ): Effect.Effect<void> =>
          Effect.gen(function* deliverQueuedLeaderWake() {
            const run =
              orchestrationStore.getActiveRun(workspaceId) ??
              orchestrationStore.getRevivableRun(workspaceId);
            if (run === null) {
              leaderWakeQueue.clear(workspaceId);
              return;
            }
            const queued: LeaderWake[] = [];
            for (
              let next = leaderWakeQueue.dequeue(workspaceId);
              next !== null;
              next = leaderWakeQueue.dequeue(workspaceId)
            ) {
              queued.push(next);
            }
            const pending: LeaderWake[] = orchestrationStore
              .listPendingWakes(run.id, MAX_WAKES_PER_DRAIN)
              .map((row) => ({ prompt: row.body, wakeId: row.id }));
            const selection = selectWakesForDrain({ pending, queued });
            for (const wake of selection.deliver) {
              logFor("chat-hub").info({
                event: "leader.wake.delivered",
                missionWorkspaceId: workspaceId,
                promptPreview: wake.prompt.slice(0, 160),
              });
              const wakeRef =
                wake.wakeId === null ? undefined : { wakeId: wake.wakeId };
              yield* startMissionTurn(workspaceId, wake.prompt, wakeRef);
            }
            if (selection.remaining > 0) {
              logFor("chat-hub").info({
                event: "leader.wake_redrive.truncated",
                missionWorkspaceId: workspaceId,
                remaining: selection.remaining,
              });
            }
          });

        /**
         * Orchestrator DAG snapshot of one Mission: the live DB projection when
         * a Phase 2 run exists, otherwise the Phase 1 `seq` synthesis.
         */
        const orchestrationSnapshotForMission = (
          row: WorkspaceRowDto
        ): MissionOrchestrationSnapshotDto => {
          const runSnapshot = scheduler.snapshotForMission(row.id);
          const snapshot =
            runSnapshot === null
              ? orchestrationSnapshotFor(row)
              : buildDbOrchestrationSnapshot(runSnapshot, {
                  approval: row.pendingApproval,
                  branch: row.branch,
                  goal: row.goal,
                  id: row.id,
                  phase: row.phase,
                  verifyRound: row.verifyRound,
                  specSummary: row.specSummary,
                  status: row.status,
                });
          if (
            row.phase === "verify" &&
            !activeTurns.has(row.id) &&
            orchestrationStore.interruptedReview(row.id) !== null
          ) {
            return { ...snapshot, awaitingResume: true };
          }
          return snapshot;
        };

        const broadcastMissionOrchestration = (
          row: WorkspaceRowDto
        ): Effect.Effect<void> =>
          broadcast({
            snapshot: orchestrationSnapshotForMission(row),
            type: "mission.orchestration.updated",
            workspaceId: row.id,
          });

        // -----------------------------------------------------------------
        // Phase 2 inner orchestration: one `OrchestrationStore` on the shared
        // SQLite connection plus the `DagScheduler` that allocates worker
        // worktrees, merges their branches behind a per-Mission mutex, and
        // projects live DAG state into `mission.orchestration.updated`.
        // -----------------------------------------------------------------

        const orchestrationStore = new OrchestrationStore(
          historyStore.orchestrationDb
        );

        /** Resolves the Mission's repo/worktree facts for the scheduler. */
        const missionGitContext = (
          missionWorkspaceId: string
        ): Effect.Effect<DagMissionContext | null> =>
          Effect.gen(function* missionGitContext() {
            const row = yield* Effect.orDie(
              historyStore.getWorkspaceRow(missionWorkspaceId)
            );
            if (row === null) {
              return null;
            }
            const project = yield* Effect.orDie(
              historyStore.getProjectById(row.projectId)
            );
            if (project === null) {
              return null;
            }
            return {
              missionBranch:
                row.branch ?? row.baseBranch ?? project.defaultBranch ?? "main",
              missionId: row.id,
              missionWorktreePath: row.worktreePath ?? project.rootPath,
              projectId: project.id,
              projectRoot: project.rootPath,
            };
          });

        /** Stops a worker's live turn (task cancel / split) without prompting. */
        const stopWorkerTurn = (
          workerWorkspaceId: string
        ): Effect.Effect<void> =>
          Effect.gen(function* stopWorkerTurn() {
            const active = activeTurns.get(workerWorkspaceId);
            if (active === undefined) {
              yield* recycleConnection(workerWorkspaceId);
              return;
            }
            yield* withSpawner(requestCancel(workerWorkspaceId)).pipe(
              Effect.asVoid
            );
          });

        /** Drops a finished worker's scripts and harness subprocess. */
        const releaseWorkerWorkspace = (
          workerWorkspaceId: string
        ): Effect.Effect<void> =>
          Effect.gen(function* releaseWorkerWorkspace() {
            // A released worker never continues: its queued prompts are stale.
            workerPromptQueue.clear(workerWorkspaceId);
            yield* scriptRunner.killWorkspace(workerWorkspaceId);
            yield* terminalManager.killWorkspace(workerWorkspaceId);
            yield* recycleConnection(workerWorkspaceId);
          });

        const dagSchedulerCallbacks: DagSchedulerCallbacks = {
          broadcastOrchestration: (missionWorkspaceId) =>
            Effect.gen(function* broadcastOrchestration() {
              const row = yield* Effect.orDie(
                historyStore.getWorkspaceRow(missionWorkspaceId)
              );
              if (row !== null && row.kind === "mission") {
                yield* broadcastMissionOrchestration(row);
              }
            }),
          cancelWorkerTurn: stopWorkerTurn,
          missionContext: missionGitContext,
          releaseWorkerWorkspace,
          requestVerify: (missionId, runId) =>
            Effect.gen(function* deliverRunReview() {
              const row = yield* requireMission(missionId);
              if (row.phase !== "build" || row.status === "done") {
                return "obsolete" as const;
              }
              if (activeTurns.has(missionId)) {
                return "deferred" as const;
              }
              const project = yield* requireProject(row);
              yield* launchVerifyTurn(row, project, { runId });
              if (orchestrationStore.pendingReviewRuns().includes(runId)) {
                return "deferred" as const;
              }
              yield* broadcastProjectsChanged(
                row.projectId,
                "mission_updated",
                row.id
              );
              yield* broadcastMissionOrchestration(
                yield* requireMission(row.id)
              );
              return "accepted" as const;
            }).pipe(Effect.forkIn(hubScope), Effect.flatMap(Fiber.join)),
          setupWorktree: (worktreePath) =>
            Effect.promise(() => runWorktreeSetup(worktreePath)),
          startWorkerTurn: (workerWorkspaceId, prompt, missionWorkspaceId) =>
            Effect.gen(function* startWorkerTurn() {
              // Workers follow the Mission's permission mode: the user already
              // delegated the build, and a worker tab stalled on a permission
              // prompt would hold its concurrency slot forever.
              yield* hydrateWorkspaceState(missionWorkspaceId);
              permissionModeByWorkspace.set(
                workerWorkspaceId,
                permissionModeFor(missionWorkspaceId)
              );
              yield* hydrateWorkspaceState(workerWorkspaceId);
              // `activeTurns` decides whether startTurn dispatches now or
              // queues the prompt behind the running turn.
              const active = activeTurns.has(workerWorkspaceId);
              yield* startMissionTurn(workerWorkspaceId, prompt);
              return active ? ("queued" as const) : ("sent" as const);
            }),
          steerWorkerTurn: (workerWorkspaceId, message) =>
            Effect.gen(function* steerWorkerTurn() {
              const live = connections.get(workerWorkspaceId);
              if (live === undefined) {
                yield* broadcast({
                  message:
                    "worker session is not live; the steer was recorded only",
                  type: "server.error",
                  workspaceId: workerWorkspaceId,
                });
                return;
              }
              const harnessId = yield* hydrateWorkspaceState(workerWorkspaceId);
              if (harnesses.dialect(harnessId).promptSteers) {
                // Concurrent steering harnesses accept the steer as a second
                // in-flight prompt, so the running turn is never interrupted.
                if (activeTurns.has(workerWorkspaceId)) {
                  yield* withSpawner(
                    startSteeringTurn(workerWorkspaceId, message)
                  );
                  return;
                }
                yield* withSpawner(startTurn(workerWorkspaceId, message));
                return;
              }
              // `vibe-acp` (Interrupt & send): cancel the live turn, wait for
              // its prompt to unwind (recycling a hung harness), then start the
              // steered turn immediately so the worker keeps its context. The
              // cancel is a steer, not a missing report, so it must not count
              // as a failed attempt.
              steerCancels.add(workerWorkspaceId);
              const cancelledTurnId = yield* withSpawner(
                requestCancel(workerWorkspaceId)
              );
              if (cancelledTurnId !== null) {
                const unwound = yield* awaitUnwindTurn(cancelledTurnId);
                if (!unwound) {
                  yield* recycleConnection(workerWorkspaceId);
                }
              }
              steerCancels.delete(workerWorkspaceId);
              yield* withSpawner(startTurn(workerWorkspaceId, message));
            }),
          wakeLeader: (leaderWorkspaceId, prompt, wake) => {
            logFor("chat-hub").info({
              event: "leader.wake",
              missionWorkspaceId: leaderWorkspaceId,
              promptPreview: prompt.slice(0, 160),
            });
            if (activeTurns.has(leaderWorkspaceId)) {
              // The brief stays relevant after the current turn: queue it for
              // delivery on turn end instead of silently dropping it.
              leaderWakeQueue.enqueue(
                leaderWorkspaceId,
                prompt,
                wake?.wakeId ?? null
              );
              logFor("chat-hub").info({
                event: "leader.wake.queued",
                missionWorkspaceId: leaderWorkspaceId,
                queued: leaderWakeQueue.size(leaderWorkspaceId),
              });
              return Effect.void;
            }
            // The fork confirms delivery from inside `startTurn`, so a write
            // that never produced a turn leaves the row `pending`.
            return startMissionTurn(leaderWorkspaceId, prompt, wake);
          },
        };

        // Startup recovery settles the attempts a crash left behind. A resume
        // or a launch that ran concurrently would act on a run before that
        // repair, so both wait on this gate.
        const recoveryGate = createCompletionGate();
        const scheduler = createDagScheduler({
          callbacks: dagSchedulerCallbacks,
          db: historyStore.orchestrationDb.db,
          // Launch preparation (worktree, codedb seed, setup install) forks on
          // the hub scope so one worker's install never blocks the scheduler.
          prepareScope: hubScope,
          recoveryGate,
          store: orchestrationStore,
        });
        dagScheduler = scheduler;

        /**
         * Queues one completed-Mission report for the project's Plan session.
         * Digests stay invisible in Plan's chat: they are delivered as a
         * `<system_progress_update>` prefix on the next outbound ACP prompt
         * and never stored as turn text.
         */
        const enqueueMissionProgress = (input: {
          readonly projectId: string;
          readonly mission: WorkspaceRowDto;
          readonly outcome: MissionProgressDigest["outcome"];
          readonly summary: string | null;
          readonly diffStat: string | null;
        }): Effect.Effect<void> =>
          Effect.orDie(
            historyStore.enqueuePlanProgressUpdate({
              digest: {
                baseBranch: input.mission.baseBranch,
                branch: input.mission.branch,
                completedAt: new Date().toISOString(),
                diffStat: input.diffStat,
                goal: input.mission.goal,
                missionId: input.mission.id,
                name: input.mission.name,
                outcome: input.outcome,
                summary: input.summary,
                workflow: input.mission.workflow ?? "full",
              },
              missionId: input.mission.id,
              projectId: input.projectId,
            })
          );

        /**
         * Plan → Mission proposal: validates git HEAD and computes the
         * collision-free branch preview, then stages an `approve_mission` gate
         * on the Plan workspace without creating a worktree yet.
         */
        const createMission = (
          planWorkspaceId: string,
          input: CreateMissionInput
        ): Effect.Effect<CreateMissionResult, MissionError> =>
          Effect.gen(function* createMission() {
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
            const preview = previewMissionWorktree({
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
            if (!preview.ok) {
              return yield* missionError(
                worktreeErrorCode(preview.reason),
                preview.message
              );
            }

            const approval: ApproveMissionGateDto = {
              baseBranch: preview.baseBranch,
              branchPreview: preview.branch,
              goal: input.goal,
              harnessId: input.harnessId ?? null,
              kind: "approve_mission",
              name: input.name,
              requestedAt: new Date().toISOString(),
              workflow: input.workflow ?? "full",
            };
            const planWorkspace = yield* applyMissionUpdate({
              pendingApproval: approval,
              workspaceId: planWorkspaceId,
            });
            yield* broadcastProjectsChanged(
              project.id,
              "mission_updated",
              planWorkspaceId
            );
            return {
              approval,
              planWorkspace,
              status: "awaiting_approval",
            };
          });

        /**
         * User approved the Mission proposal on Plan: allocates the worktree,
         * persists the Mission (`todo`/`specify`), clears the Plan gate, and
         * starts the `specify` turn.
         */
        const approveMissionCreation = (
          planWorkspaceId: string,
          baseBranchOverride?: string
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* approveMissionCreation() {
            const plan = yield* requireWorkspaceRow(planWorkspaceId);
            if (plan.kind !== "plan") {
              return yield* missionError(
                "wrong_workspace_kind",
                "approve_mission is only available on a Plan workspace"
              );
            }
            const approval = plan.pendingApproval;
            if (approval === null || approval.kind !== "approve_mission") {
              return yield* missionError(
                "invalid_transition",
                "this Plan workspace has no pending Mission proposal"
              );
            }
            const project = yield* requireProject(plan);
            const trimmedOverride = baseBranchOverride?.trim();
            const requestedBaseBranch =
              trimmedOverride !== undefined && trimmedOverride.length > 0
                ? trimmedOverride
                : approval.baseBranch;
            if (
              trimmedOverride !== undefined &&
              trimmedOverride.length > 0 &&
              !branchExists(project.rootPath, requestedBaseBranch)
            ) {
              return yield* missionError(
                "invalid_input",
                `unknown base branch: ${requestedBaseBranch}`
              );
            }
            const rows = yield* Effect.orDie(
              historyStore.listProjectWorkspaces(project.id)
            );
            const missions = rows.filter((row) => row.kind === "mission");
            const created = createMissionWorktree({
              baseBranch: requestedBaseBranch,
              missionName: approval.name,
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
              return yield* missionError(
                worktreeErrorCode(created.reason),
                created.message
              );
            }

            const workspaceId = missionWorkspaceId(
              project.id,
              created.slug,
              rows
            );
            const pinned = approval.harnessId !== null;
            const roleConfig = pinned
              ? null
              : yield* profileRoleConfig("specify");
            const harnessId = harnesses.normalize(
              approval.harnessId ?? roleConfig?.harnessId ?? null
            );
            const createInput: MissionRowCreate = {
              baseBranch: created.baseBranch,
              branch: created.branch,
              goal: approval.goal,
              harnessId,
              modelId: roleConfig?.modelId ?? null,
              name: approval.name,
              overridesProfile: pinned,
              phase: "specify",
              projectId: project.id,
              status: "todo",
              thinkingLevel: roleConfig?.thinkingLevel ?? null,
              workflow: approval.workflow ?? "full",
              workspaceId,
              worktreePath: created.worktreePath,
            };
            const row = yield* Effect.orDie(
              historyStore.createMissionRow(createInput)
            );
            yield* applyMissionUpdate({
              pendingApproval: null,
              workspaceId: planWorkspaceId,
            });
            yield* emitGateCheckpoint(planWorkspaceId, {
              detail: approval.name,
              gate: {
                branch: created.branch,
                kind: "mission",
                outcome: "approved",
                specTab: "Proposal.md",
              },
              kind: "notice",
              label: "Mission Created",
              tone: "info",
            });
            harnessByWorkspace.set(workspaceId, harnessId);
            overridesProfileByWorkspace.set(workspaceId, pinned);
            const planPermissionMode = permissionModeFor(planWorkspaceId);
            permissionModeByWorkspace.set(workspaceId, planPermissionMode);
            if (planPermissionMode !== "ask") {
              yield* persistPermissionMode(workspaceId, planPermissionMode);
            }
            yield* broadcastProjectsChanged(
              project.id,
              "mission_updated",
              planWorkspaceId
            );
            yield* broadcastProjectsChanged(
              project.id,
              "mission_created",
              workspaceId
            );
            yield* broadcastMissionOrchestration(row);
            // Give the Mission the project's warm `codedb` index (CoW clone)
            // before its first turn, capped and best-effort: an absent `codedb`
            // or an unindexed project only means the Mission starts cold.
            yield* Effect.promise(() =>
              seedCodedbIndex(project.rootPath, created.worktreePath)
            );
            // The Mission worktree runs the project's own setup command
            // (e.g. `bun install`) in the background: best-effort and
            // non-blocking — the specify turn starts immediately and never
            // waits on installs.
            yield* Effect.forkIn(hubScope)(
              Effect.promise(() => runWorktreeSetup(created.worktreePath)).pipe(
                Effect.tap((result) =>
                  Effect.sync(() => {
                    if (result.ok) {
                      logFor("chat-hub").info({
                        event: "worktree_setup",
                        command: result.command ?? null,
                        worktreePath: created.worktreePath,
                      });
                    } else {
                      logFor("chat-hub").warn({
                        event: "worktree_setup_failed",
                        command: result.command ?? null,
                        tail: result.tail.join(" | "),
                        worktreePath: created.worktreePath,
                      });
                    }
                  })
                )
              )
            );
            yield* startMissionTurn(
              workspaceId,
              buildSpecifyPrompt(missionPromptContext(row, created.baseBranch))
            );
            return { mission: row };
          });

        /**
         * Clears any open approval or review gate on a workspace, moving an
         * `in_review` Mission back to `build` so the agent can revise and call
         * `transition_mission` again. Used by both explicit **Dismiss** and
         * user prompt auto-dismiss.
         */
        interface DismissedGateInfo {
          readonly label: string;
          readonly retriggerHint: string;
        }

        const dismissOpenGate = (
          workspaceId: string
        ): Effect.Effect<
          {
            readonly row: WorkspaceRowDto | null;
            readonly dismissed?: DismissedGateInfo;
          },
          MissionError
        > =>
          Effect.gen(function* dismissOpenGate() {
            const row = yield* Effect.orDie(
              historyStore.getWorkspaceRow(workspaceId)
            );
            if (row === null) {
              return { row: null };
            }
            const approval = row.pendingApproval;
            if (approval !== null) {
              const updated = yield* applyMissionUpdate({
                pendingApproval: null,
                workspaceId,
              });
              let dismissed: DismissedGateInfo;
              if (approval.kind === "approve_mission") {
                dismissed = {
                  label: "Mission Approval Gate",
                  retriggerHint: "create_mission",
                };
                yield* emitGateCheckpoint(workspaceId, {
                  detail: approval.name,
                  gate: { kind: "mission", outcome: "dismissed" },
                  kind: "notice",
                  label: "Mission Dismissed",
                  tone: "info",
                });
              } else if (approval.kind === "approve_build") {
                dismissed = {
                  label: "Build Gate",
                  retriggerHint:
                    'transition_mission({ to: "build", specSummary })',
                };
                yield* emitGateCheckpoint(workspaceId, {
                  gate: { kind: "build", outcome: "dismissed" },
                  kind: "notice",
                  label: "Build Gate Dismissed",
                  tone: "info",
                });
              } else if (approval.kind === "approve_onboarding") {
                dismissed = {
                  label: "Onboarding Approval Gate",
                  retriggerHint: 'transition_mission({ to: "done", summary })',
                };
                yield* emitGateCheckpoint(workspaceId, {
                  gate: { kind: "onboarding", outcome: "dismissed" },
                  kind: "notice",
                  label: "Onboarding Dismissed",
                  tone: "info",
                });
              } else {
                dismissed = {
                  label: "Merge Gate",
                  retriggerHint: 'transition_mission({ to: "verify" })',
                };
                yield* emitGateCheckpoint(workspaceId, {
                  gate: { kind: "review", outcome: "dismissed" },
                  kind: "notice",
                  label: "Merge Dismissed",
                  tone: "info",
                });
              }
              yield* broadcastProjectsChanged(
                updated.projectId,
                "mission_updated",
                workspaceId
              );
              return { row: updated, dismissed };
            }
            if (row.kind === "mission" && row.status === "in_review") {
              const updated = yield* applyMissionUpdate({
                pendingApproval: null,
                phase: "build",
                status: "in_progress",
                workspaceId,
              });
              yield* emitGateCheckpoint(workspaceId, {
                gate: { kind: "review", outcome: "dismissed" },
                kind: "notice",
                label: "Review Dismissed",
                tone: "info",
              });
              yield* broadcastProjectsChanged(
                updated.projectId,
                "mission_updated",
                workspaceId
              );
              return {
                row: updated,
                dismissed: {
                  label: "Review Gate",
                  retriggerHint: 'transition_mission({ to: "verify" })',
                },
              };
            }
            return { row };
          });

        /** Dismisses an open approval or review gate on Plan or Mission. */
        const dismissMissionCreation = (
          workspaceId: string
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* dismissMissionCreation() {
            const row = yield* requireWorkspaceRow(workspaceId);
            const result = yield* dismissOpenGate(workspaceId);
            return { mission: result.row ?? row };
          });

        /** Fresh, zero-history verify session: only spec + diff + worktree. */
        const launchVerifyTurn = (
          row: WorkspaceRowDto,
          project: ProjectRow,
          options?: Omit<ReviewTurnReservation, "round">
        ): Effect.Effect<void, MissionError> =>
          reviewTurnLock.withLock(
            row.id,
            Effect.gen(function* launchVerifyTurn() {
              const current = yield* requireMission(row.id);
              const expectedPhase =
                options?.runId === undefined ? "verify" : "build";
              if (
                activeTurns.has(row.id) ||
                current.status !== "in_progress" ||
                current.phase !== expectedPhase ||
                current.verifyRound !== row.verifyRound
              ) {
                return;
              }
              const resumeTurnId = options?.resumeTurnId;
              const interrupted =
                resumeTurnId === undefined
                  ? null
                  : orchestrationStore.interruptedReview(row.id, resumeTurnId);
              if (resumeTurnId !== undefined && interrupted === null) {
                return;
              }
              const prompt =
                interrupted === null
                  ? verifyPromptFor(current, project.defaultBranch)
                  : `${interrupted.prompt}\n\nResume this interrupted review. Inspect current state before repeating checks.`;
              // The Adversarial Review session follows the active Profile's
              // `verify` role unless this workspace pinned its own settings.
              if (!(yield* overridesProfileFor(row.id))) {
                yield* applyRoleConfig(row.id, "verify");
              }
              // Drop the warm build subprocess and its stored session so the
              // reviewer cannot inherit the builder's assumptions.
              yield* recycleConnection(row.id);
              const reviewHarnessId = harnessIdFor(row.id);
              yield* Effect.orDie(
                historyStore.clearWorkspaceHarnessSession(
                  row.id,
                  reviewHarnessId
                )
              );
              yield* Effect.orDie(
                historyStore.setWorkspaceSession({
                  harnessId: reviewHarnessId,
                  harnessSessionId: null,
                  workspaceId: row.id,
                })
              );
              yield* withSpawner(
                startTurn(row.id, prompt, {
                  review: {
                    round: current.verifyRound + 1,
                    runId: options?.runId ?? interrupted?.runId,
                    resumeTurnId,
                  },
                  suppressHandoff: true,
                })
              );
            })
          );

        /**
         * Mission lifecycle transitions: `build` (`specSummary`) records the
         * spec and opens the Approve to Build gate, `verify` starts the fresh
         * adversarial session immediately, and `done` completes an
         * `onboarding` Mission with an optional `summary`.
         */
        const transitionMission = (
          workspaceId: string,
          input: TransitionMissionInput
        ): Effect.Effect<WorkspaceRowDto, MissionError> =>
          Effect.gen(function* transitionMission() {
            const row = yield* requireMission(workspaceId);
            if (row.status === "done") {
              return yield* missionError(
                "invalid_transition",
                "this Mission is already done"
              );
            }
            const project = yield* requireProject(row);

            if (input.to === "done") {
              if (row.phase !== "onboarding") {
                return yield* missionError(
                  "invalid_transition",
                  'transition_mission({ to: "done" }) is only valid for onboarding Missions'
                );
              }
              const summary = input.summary?.trim();
              const commitMessage = input.commitMessage?.trim();
              const specSummary =
                summary === undefined || summary.length === 0
                  ? row.specSummary
                  : summary;
              const updated = yield* applyMissionUpdate({
                pendingApproval: {
                  ...(commitMessage !== undefined && commitMessage.length > 0
                    ? { commitMessage }
                    : {}),
                  kind: "approve_onboarding",
                  requestedAt: new Date().toISOString(),
                  summary:
                    specSummary ??
                    "Workspace setup complete (git, AGENTS.md, .agents/sakti.json).",
                },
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
              let { branch } = row;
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
              // A planned task DAG is validated here, while the Mission is
              // still specifying, so a cycle or a bad key never reaches
              // `approveBuild` and the persisted gate carries the exact graph.
              const plannedDag =
                input.tasks === undefined
                  ? null
                  : validateDagSpec(input.tasks, input.edges ?? []);
              if (plannedDag !== null && !plannedDag.ok) {
                return yield* missionError("invalid_input", plannedDag.message);
              }
              const approval: MissionApprovalDto = {
                branchName: branch,
                kind: "approve_build",
                requestedAt: new Date().toISOString(),
                specSummary,
                ...(plannedDag === null || !plannedDag.ok
                  ? {}
                  : {
                      edges: plannedDag.edges,
                      recommendedMode:
                        plannedDag.tasks.length > 1 ? "dag" : "seq",
                      taskCount: plannedDag.tasks.length,
                      tasks: plannedDag.tasks,
                    }),
              };
              const updated = yield* applyMissionUpdate({
                branch,
                pendingApproval: approval,
                specSummary,
                ...(input.workflow === undefined
                  ? {}
                  : { workflow: input.workflow }),
                workspaceId,
              });
              yield* broadcastProjectsChanged(
                updated.projectId,
                "mission_updated",
                workspaceId
              );
              yield* broadcastMissionOrchestration(updated);
              return updated;
            }

            if (row.phase !== "build") {
              return yield* missionError(
                "invalid_transition",
                `transition_mission({ to: "verify" }) requires the build phase (currently ${row.phase})`
              );
            }
            // The orchestrator owns the build → verify handoff: while its run is
            // still scheduling or merging, a Leader calling this would strand
            // running workers on a Mission that already left `build`. The run is
            // marked `completed` before the scheduler requests the verify handoff, so the
            // automatic handoff always passes this guard.
            const activeRun = scheduler.snapshotForMission(workspaceId);
            if (
              activeRun !== null &&
              (SCHEDULABLE_RUN_STATUSES.includes(activeRun.run.status) ||
                activeRun.run.status === "interrupted")
            ) {
              return yield* missionError(
                "invalid_transition",
                'transition_mission({ to: "verify" }) is unavailable while the orchestration run is still in progress; the Mission switches to verify automatically once every Work Slice has merged'
              );
            }
            const reviewing = yield* applyMissionUpdate({
              phase: "verify",
              workspaceId,
            });
            yield* broadcastProjectsChanged(
              reviewing.projectId,
              "mission_updated",
              workspaceId
            );
            yield* broadcastMissionOrchestration(reviewing);
            if (activeTurns.has(workspaceId)) {
              pendingVerifies.add(workspaceId);
            } else {
              yield* launchVerifyTurn(reviewing, project);
            }
            return reviewing;
          });

        /**
         * Runs after a verify turn settles: a clean pass advances to
         * **In Review**, findings loop back into `build` (bounded to
         * `MAX_VERIFY_ROUNDS`), and a capped Mission is handed to the user.
         */
        const finishVerifyTurn = (
          workspaceId: string,
          transcript: string
        ): Effect.Effect<void> =>
          Effect.gen(function* finishVerifyTurn() {
            const row = yield* Effect.orDie(
              historyStore.getWorkspaceRow(workspaceId)
            );
            if (
              row === null ||
              row.kind !== "mission" ||
              row.phase !== "verify" ||
              row.status !== "in_progress"
            ) {
              return;
            }
            const project = yield* Effect.orDie(
              historyStore.getProjectById(row.projectId)
            );
            const baseBranch =
              row.baseBranch ?? project?.defaultBranch ?? "main";
            const round = row.verifyRound + 1;
            const verdict = parseVerifyVerdict(transcript);
            const findings = extractVerifyFindings(transcript);
            logFor("chat-hub").info({
              event: "mission.verify",
              verdict,
              round,
              workspaceId,
            });

            if (verdict === "pass" || round >= MAX_VERIFY_ROUNDS) {
              const updated = yield* Effect.orDie(
                historyStore.updateMissionRow({
                  pendingApproval: null,
                  phase: "verify",
                  verifyRound: round,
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
              yield* broadcastMissionOrchestration(updated);
              return;
            }

            const updated = yield* Effect.orDie(
              historyStore.updateMissionRow({
                phase: "build",
                verifyRound: round,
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
            yield* broadcastMissionOrchestration(updated);
            yield* startMissionTurn(
              workspaceId,
              buildBuildPrompt(
                missionPromptContext(updated, baseBranch),
                findings
              )
            );
          });

        /**
         * Approve to Build: clears the gate and starts the build. `seq` keeps
         * the Phase 1 single-worker leader loop; `dag` fans the validated task
         * DAG out across parallel worker workspaces; `max` (contract-first)
         * does the same and appends the final `wire-integrate` task.
         */
        const approveBuild = (
          workspaceId: string,
          mode: BuildExecutionMode = "seq"
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* approveBuild() {
            const row = yield* requireMission(workspaceId);
            if (row.workflow === "onboarding") {
              return yield* missionError(
                "invalid_transition",
                'an onboarding Mission completes with transition_mission({ to: "done" }) and never builds'
              );
            }
            const approval = row.pendingApproval;
            if (approval === null || approval.kind !== "approve_build") {
              return yield* missionError(
                "invalid_transition",
                "this Mission is not waiting for Approve to Build"
              );
            }
            const project = yield* requireProject(row);
            if (mode === "dag" || mode === "max") {
              return yield* approveDagBuild({
                approval,
                baseBranch: project.defaultBranch ?? "main",
                mode,
                workspaceId,
              });
            }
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
            yield* emitGateCheckpoint(workspaceId, {
              gate: {
                branch: updated.branch ?? undefined,
                kind: "build",
                mode: "seq",
                outcome: "approved",
                specTab: "Spec",
              },
              kind: "notice",
              label: "Approved to Build",
              tone: "info",
            });
            yield* broadcastMissionOrchestration(updated);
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
         * Approve to Build in `dag` / `max` mode: re-validates the DAG the
         * specify turn planned (falling back to one worker task seeded from
         * `specSummary`). `dag` lets the scheduler spawn the workers
         * immediately; `max` parks the DAG and runs a **Leader** **Contract
         * Freeze** turn first, and only `launch_workers` starts the run.
         */
        const approveDagBuild = (input: {
          readonly approval: ApproveBuildGateDto;
          readonly baseBranch: string;
          readonly mode: "dag" | "max";
          readonly workspaceId: string;
        }): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* approveDagBuild() {
            const graph = validateDagSpec(
              input.approval.tasks === undefined ||
                input.approval.tasks.length === 0
                ? dagFromSpecSummary(input.approval.specSummary)
                : input.approval.tasks,
              input.approval.edges ?? []
            );
            if (!graph.ok) {
              return yield* missionError("invalid_input", graph.message);
            }
            const activeRun = orchestrationStore.getActiveRun(
              input.workspaceId
            );
            if (activeRun !== null) {
              return yield* missionError(
                "invalid_transition",
                `this Mission already has a ${activeRun.mode} orchestration run`
              );
            }
            const plan: PendingMaxBuildPlan = {
              edges: graph.edges,
              specSummary: input.approval.specSummary,
              tasks: graph.tasks,
            };
            const updated = yield* applyMissionUpdate({
              pendingApproval: null,
              ...(input.mode === "max" ? { pendingMaxBuild: plan } : {}),
              phase: "build",
              specSummary: input.approval.specSummary,
              status: "in_progress",
              workspaceId: input.workspaceId,
            });
            yield* broadcastProjectsChanged(
              updated.projectId,
              "mission_updated",
              input.workspaceId
            );
            yield* emitGateCheckpoint(input.workspaceId, {
              gate: {
                branch: updated.branch ?? undefined,
                kind: "build",
                mode: input.mode,
                outcome: "approved",
                specTab: "Spec",
              },
              kind: "notice",
              label: "Approved to Build",
              tone: "info",
            });
            yield* broadcastMissionOrchestration(updated);
            // The Leader session still owns the DAG: it wakes on worker
            // questions and failures, so it follows the `build` role.
            if (!(yield* overridesProfileFor(input.workspaceId))) {
              yield* applyRoleConfig(input.workspaceId, "build");
            }
            if (input.mode === "max") {
              // Contract First: fanning out now would cut every worker
              // worktree before the shared contracts exist on the branch.
              maxBuildNudged.delete(input.workspaceId);
              yield* startMissionTurn(
                input.workspaceId,
                buildContractFreezePrompt({
                  context: missionPromptContext(
                    updated,
                    updated.baseBranch ?? input.baseBranch
                  ),
                  edges: plan.edges,
                  tasks: plan.tasks,
                })
              );
              return { mission: updated };
            }
            // A DAG that cannot be persisted reopens the Approve to Build gate
            // instead of stranding the Mission in a build phase with no run.
            return yield* Effect.matchEffect(
              scheduler.startDagRun({
                edges: graph.edges,
                missionId: input.workspaceId,
                mode: input.mode,
                tasks: graph.tasks,
              }),
              {
                onFailure: (error: MissionError) =>
                  Effect.gen(function* approveDagBuild() {
                    const restored = yield* applyMissionUpdate({
                      pendingApproval: input.approval,
                      phase: "specify",
                      workspaceId: input.workspaceId,
                    });
                    yield* broadcast({
                      message: error.message,
                      type: "server.error",
                      workspaceId: input.workspaceId,
                    });
                    yield* broadcastProjectsChanged(
                      restored.projectId,
                      "mission_updated",
                      input.workspaceId
                    );
                    yield* broadcastMissionOrchestration(restored);
                    return { mission: restored };
                  }),
                onSuccess: () => Effect.succeed({ mission: updated }),
              }
            );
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
          Effect.gen(function* completeMerge() {
            const row = yield* requireMission(workspaceId);
            if (row.workflow === "onboarding") {
              return yield* missionError(
                "invalid_transition",
                'an onboarding Mission has no branch to merge; complete it with transition_mission({ to: "done" })'
              );
            }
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
            // Captured before the worktree is dropped: the Plan digest keeps a
            // bounded diffstat of what landed on the base branch.
            const diffStat = gitDiffStat(
              project.rootPath,
              row.baseBranch ?? project.defaultBranch ?? "main",
              row.branch
            );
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
              yield* terminalManager.killWorkspace(workspaceId);
              const updated = yield* applyMissionUpdate({
                pendingApproval: null,
                phase: "done",
                status: "done",
                worktreePath: null,
                workspaceId,
              });
              yield* enqueueMissionProgress({
                diffStat,
                mission: updated,
                outcome: "merged",
                projectId: updated.projectId,
                summary: updated.specSummary,
              });
              yield* broadcastProjectsChanged(
                updated.projectId,
                "mission_merged",
                workspaceId
              );
              yield* emitGateCheckpoint(workspaceId, {
                detail: row.branch ?? undefined,
                gate: {
                  branch: row.baseBranch ?? undefined,
                  kind: "review",
                  outcome: "merged",
                },
                kind: "notice",
                label: `Merged to ${row.baseBranch ?? "main"}`,
                tone: "info",
              });
              yield* broadcastMissionOrchestration(updated);
              return { mission: updated };
            }

            const conflict: MissionConflictDto = {
              conflicts: merged.conflicts,
              message: merged.message,
            };
            // `main` is pristine again; stay in verify so the retry is safe.
            const updated = yield* applyMissionUpdate({
              phase: "verify",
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
              // Conflict Recovery repairs conflicted files inside the worktree
              // directly so retry merge succeeds without looping build → verify:
              // restore the Build role when following the active Profile.
              if (!(yield* overridesProfileFor(workspaceId))) {
                yield* applyRoleConfig(workspaceId, "build");
              }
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
          workspaceId: string,
          options?: {
            readonly commit?: boolean | undefined;
            readonly commitMessage?: string | undefined;
          }
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* markDone() {
            const row = yield* requireMission(workspaceId);
            const project = yield* requireProject(row);
            const onboarding =
              row.workflow === "onboarding" || row.phase === "onboarding";
            if (onboarding && options?.commit === true) {
              const gateMessage =
                row.pendingApproval?.kind === "approve_onboarding"
                  ? row.pendingApproval.commitMessage
                  : undefined;
              const committed = commitOnboardingChanges(
                project.rootPath,
                options.commitMessage?.trim() ||
                  gateMessage ||
                  "chore: configure project onboarding"
              );
              if (!committed.ok) {
                return yield* missionError(
                  "contract_commit_failed",
                  committed.error ?? "Failed to commit onboarding changes"
                );
              }
            }
            const diffStat =
              row.branch === null || row.baseBranch === null
                ? null
                : gitDiffStat(project.rootPath, row.baseBranch, row.branch);
            const updated = yield* applyMissionUpdate({
              pendingApproval: null,
              phase: "done",
              status: "done",
              workspaceId,
            });
            yield* enqueueMissionProgress({
              diffStat,
              mission: updated,
              outcome: "done",
              projectId: updated.projectId,
              summary: updated.specSummary,
            });
            yield* broadcastProjectsChanged(
              updated.projectId,
              "mission_updated",
              workspaceId
            );
            yield* emitGateCheckpoint(workspaceId, {
              gate: {
                kind: onboarding ? "onboarding" : "review",
                outcome: "done",
                ...(onboarding && updated.specSummary !== null
                  ? { specTab: "Spec" }
                  : {}),
              },
              kind: "notice",
              label: onboarding ? "Onboarding Confirmed" : "Marked Done",
              tone: "info",
            });
            return { mission: updated };
          });

        /** Archive: frees worktree disk, keeps branch ref + transcript. */
        const archiveMission = (
          workspaceId: string
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* archiveMission() {
            const row = yield* requireMission(workspaceId);
            const project = yield* requireProject(row);
            yield* scriptRunner.killWorkspace(workspaceId);
            yield* terminalManager.killWorkspace(workspaceId);
            // Onboarding Missions run in the project root (`worktreePath: null`);
            // never hand the root checkout to `git worktree remove`.
            if (
              row.worktreePath !== null &&
              row.worktreePath !== project.rootPath
            ) {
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

        /**
         * Plan → Onboarding Mission: one setup Mission on the project root that
         * initializes git, writes `AGENTS.md` + `.agents/sakti.json`, and
         * records the user's per-phase skill preferences. Idempotent: an active
         * (`status !== "done"`, non-archived) onboarding Mission is returned
         * instead of spawning a duplicate.
         */
        const startOnboarding = (
          planWorkspaceId: string
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* startOnboarding() {
            const plan = yield* requireWorkspaceRow(planWorkspaceId);
            if (plan.kind !== "plan") {
              return yield* missionError(
                "wrong_workspace_kind",
                "start_onboarding is only available on a Plan workspace"
              );
            }
            const project = yield* requireProject(plan);
            const rows = yield* Effect.orDie(
              historyStore.listProjectWorkspaces(project.id)
            );
            const existing = rows.find(
              (candidate) =>
                candidate.kind === "mission" &&
                candidate.workflow === "onboarding" &&
                candidate.status !== "done" &&
                candidate.status !== "archived"
            );
            if (existing !== undefined) {
              yield* broadcastProjectsChanged(
                project.id,
                "mission_updated",
                existing.id
              );
              return { mission: existing };
            }

            const workspaceId = missionWorkspaceId(
              project.id,
              "project-onboarding",
              rows
            );
            const currentBranch =
              resolveCurrentBranch(project.rootPath) ??
              project.defaultBranch ??
              "main";
            const roleConfig = yield* profileRoleConfig("build");
            const harnessId = harnesses.normalize(
              roleConfig?.harnessId ?? null
            );
            const row = yield* Effect.orDie(
              historyStore.createMissionRow({
                baseBranch: currentBranch,
                branch: currentBranch,
                goal: "Set up git, AGENTS.md, .agents/sakti.json, and workflow skill preferences.",
                harnessId,
                modelId: roleConfig?.modelId ?? null,
                name: "Project Onboarding",
                overridesProfile: false,
                phase: "onboarding",
                projectId: project.id,
                status: "in_progress",
                thinkingLevel: roleConfig?.thinkingLevel ?? null,
                workflow: "onboarding",
                workspaceId,
                worktreePath: null,
              })
            );
            harnessByWorkspace.set(workspaceId, harnessId);
            overridesProfileByWorkspace.set(workspaceId, false);
            if (!(yield* overridesProfileFor(workspaceId))) {
              yield* applyRoleConfig(workspaceId, "build");
            }
            yield* broadcastProjectsChanged(
              project.id,
              "mission_created",
              workspaceId
            );
            yield* broadcastMissionOrchestration(row);
            yield* startMissionTurn(
              workspaceId,
              buildOnboardingPrompt(missionPromptContext(row, currentBranch))
            );
            return { mission: row };
          });

        const missionAction = (
          workspaceId: string,
          action: MissionAction,
          actionOptions?: {
            readonly mode?: BuildExecutionMode | undefined;
            readonly baseBranch?: string | undefined;
            readonly commit?: boolean | undefined;
            readonly commitMessage?: string | undefined;
          }
        ): Effect.Effect<MissionActionOutcome, MissionError> => {
          switch (action) {
            case "approve_mission": {
              return approveMissionCreation(
                workspaceId,
                actionOptions?.baseBranch
              );
            }
            case "dismiss_mission": {
              return dismissMissionCreation(workspaceId);
            }
            case "approve_build": {
              return approveBuild(workspaceId, actionOptions?.mode);
            }
            case "complete_merge": {
              return completeMerge(workspaceId);
            }
            case "mark_done": {
              return markDone(workspaceId, {
                commit: actionOptions?.commit,
                commitMessage: actionOptions?.commitMessage,
              });
            }
            case "start_onboarding": {
              return startOnboarding(workspaceId);
            }
            case "archive": {
              return archiveMission(workspaceId);
            }
          }
        };

        const boundExploreToolCalls = new Set<string>();

        const runExploreSubagent = (
          workspaceId: string,
          input: { readonly task: string; readonly cwd?: string | undefined }
        ): Effect.Effect<
          {
            readonly summary: string;
            readonly targetCwd: string;
            readonly codedbActive: boolean;
            readonly durationMs: number;
          },
          MissionError
        > =>
          Effect.gen(function* runExploreSubagent() {
            const startedAt = Date.now();
            const row = yield* requireWorkspaceRow(workspaceId);
            const project = yield* requireProject(row);
            const baseCwd = row.worktreePath ?? project.rootPath;
            const rawCwd = input.cwd?.trim();
            const targetCwd =
              rawCwd !== undefined && rawCwd.length > 0
                ? path.resolve(baseCwd, rawCwd)
                : baseCwd;

            if (
              !fs.existsSync(targetCwd) ||
              !fs.statSync(targetCwd).isDirectory()
            ) {
              return yield* missionError(
                "invalid_input",
                `explore cwd does not exist or is not a directory: ${targetCwd}`
              );
            }

            // Bind to the most recent pending `explore` toolCall on the parent turn.
            const activeParent = activeTurns.get(workspaceId);
            let parentToolCallId: string | undefined;
            if (activeParent !== undefined) {
              for (const [id, payload] of activeParent.toolCalls.entries()) {
                const name = (payload.toolName ?? "").trim().toLowerCase();
                if (
                  (name === "explore" ||
                    name.endsWith("__explore") ||
                    name.endsWith(".explore")) &&
                  payload.status === "pending" &&
                  !boundExploreToolCalls.has(id)
                ) {
                  parentToolCallId = id;
                }
              }
              if (parentToolCallId !== undefined) {
                boundExploreToolCalls.add(parentToolCallId);
              }
            }

            const exploreId = randomUUID();
            const roleConfig = yield* profileRoleConfig("build");
            const harnessId = harnesses.normalize(
              roleConfig?.harnessId ?? null
            );
            const launched = harnesses.launch({
              harnessId,
              permissionMode: "ask",
            });
            const codedbServer = codedbMcpServerFor({ cwd: targetCwd });
            const codedbActive = codedbServer !== undefined;
            if (codedbActive) {
              yield* Effect.promise(() =>
                ensureCodedbIndex(targetCwd).catch(() => false)
              );
            }

            const harnessLabel =
              harnessId === "antigravity" ? "Antigravity" : "Mistral Vibe";
            const modelLabel = roleConfig?.modelId ?? undefined;

            const emitExplore = (
              patch: Partial<{
                readonly status: "running" | "completed" | "error";
                readonly blockId: string;
                readonly settled: boolean;
                readonly payload: Extract<
                  BlockPayload,
                  { kind: "text" | "thinking" | "tool_call" }
                >;
                readonly summary: string;
                readonly durationMs: number;
              }>
            ): Effect.Effect<void> =>
              broadcast({
                type: "explore.update",
                workspaceId,
                exploreId,
                ...(parentToolCallId === undefined
                  ? {}
                  : { toolCallId: parentToolCallId }),
                status: patch.status ?? "running",
                task: input.task,
                targetCwd,
                codedbActive,
                harnessLabel,
                ...(modelLabel === undefined ? {} : { modelLabel }),
                ...(patch.blockId === undefined
                  ? {}
                  : { blockId: patch.blockId }),
                ...(patch.settled === undefined
                  ? {}
                  : { settled: patch.settled }),
                ...(patch.payload === undefined
                  ? {}
                  : { payload: patch.payload }),
                ...(patch.summary === undefined
                  ? {}
                  : { summary: patch.summary }),
                ...(patch.durationMs === undefined
                  ? {}
                  : { durationMs: patch.durationMs }),
              });

            yield* emitExplore({ status: "running" });

            const textBlockId = `${exploreId}:text`;
            const thinkingBlockId = `${exploreId}:thinking`;
            const subToolCalls = new Map<
              string,
              Extract<BlockPayload, { kind: "tool_call" }>
            >();
            let summaryText = "";

            const exploreMcpServers = (codedbServer === undefined
              ? []
              : [codedbServer]) as unknown as readonly AcpMcpServer[];

            const runScopedExplore = Effect.scoped(
              Effect.gen(function* runScopedExplore() {
                const connection = yield* connect({
                  command: harnessCommand(launched.spec),
                  cwd: targetCwd,
                  dialect: launched.dialect,
                  mcpServers: exploreMcpServers,
                  downgradeBypassMode: true,
                  ...(options.startupTimeoutMs === undefined
                    ? {}
                    : { startupTimeoutMs: options.startupTimeoutMs }),
                  onNotification: (notification) =>
                    Effect.gen(function* onExploreNotification() {
                      if (notification.method !== "session/update") {
                        return;
                      }
                      const raw = notification.params as
                        | { update?: Record<string, unknown> }
                        | undefined;
                      const update = raw?.update as
                        | {
                            sessionUpdate?: string;
                            content?: { text?: string };
                            toolCallId?: string;
                            title?: string;
                            kind?: string;
                            status?: string;
                            rawInput?: unknown;
                            rawOutput?: unknown;
                            locations?: readonly { path?: string }[];
                          }
                        | undefined;
                      if (update === undefined) {
                        return;
                      }
                      const kind = update.sessionUpdate;
                      if (kind === "agent_message_chunk") {
                        const chunk = update.content?.text ?? "";
                        if (chunk.length > 0) {
                          summaryText += chunk;
                          yield* emitExplore({
                            blockId: textBlockId,
                            payload: { kind: "text", text: chunk },
                            settled: false,
                          });
                        }
                        return;
                      }
                      if (kind === "agent_thought_chunk") {
                        const chunk = update.content?.text ?? "";
                        if (chunk.length > 0) {
                          yield* emitExplore({
                            blockId: thinkingBlockId,
                            payload: { kind: "thinking", text: chunk },
                            settled: false,
                          });
                        }
                        return;
                      }
                      if (kind === "tool_call" || kind === "tool_call_update") {
                        if (typeof update.toolCallId !== "string") {
                          return;
                        }
                        const merged = mergeToolCallPayload(
                          subToolCalls.get(update.toolCallId),
                          update as Parameters<typeof mergeToolCallPayload>[1]
                        );
                        subToolCalls.set(update.toolCallId, merged);
                        yield* emitExplore({
                          blockId: update.toolCallId,
                          payload: merged,
                          settled: merged.status !== "pending",
                        });
                      }
                    }),
                  onRequest: (method, params) =>
                    Effect.gen(function* onExploreRequest() {
                      if (method !== "session/request_permission") {
                        return {};
                      }
                      const p = params as {
                        toolCall?: {
                          _meta?: Record<string, unknown>;
                          toolCallId?: string;
                          title?: string;
                        };
                        options?: {
                          optionId?: string;
                          kind?: string;
                        }[];
                        _meta?: Record<string, unknown>;
                      };
                      const tcId = p.toolCall?.toolCallId ?? "";
                      const knownTool = tcId
                        ? subToolCalls.get(tcId)
                        : undefined;
                      const guard = evaluatePhasePermission({
                        codedbActive,
                        cwd: targetCwd,
                        knownRawInput: knownTool?.rawInput,
                        params,
                        policyMode: "plan",
                        projectRoot: targetCwd,
                        title: p.toolCall?.title ?? knownTool?.title,
                        toolKind: knownTool?.toolKind,
                        toolName: knownTool?.toolName,
                      });
                      if (guard.allowAutoApprove) {
                        const allowOption =
                          p.options?.find((o) => o.kind === "allow_once")
                            ?.optionId ??
                          p.options?.[0]?.optionId ??
                          "allow_once";
                        return {
                          outcome: {
                            optionId: allowOption,
                            outcome: "selected",
                          },
                        };
                      }
                      return buildPermissionRejectOutcome(p.options ?? []);
                    }),
                });

                yield* connection.ensureSession({
                  roleDirective:
                    "You are a read-only Explore subagent. Investigate the codebase thoroughly using codedb, read, and search tools. Never modify files. Return a concise, factual Markdown summary with exact file paths and symbol names.",
                  suppressInlineDirective: true,
                });

                if (roleConfig?.modelId) {
                  yield* Effect.ignore(
                    connection.setConfigOption("model", roleConfig.modelId)
                  );
                }
                if (roleConfig?.thinkingLevel) {
                  yield* Effect.ignore(
                    connection.setConfigOption(
                      "thinking",
                      roleConfig.thinkingLevel
                    )
                  );
                }

                yield* connection.prompt(input.task);
              })
            ).pipe(
              Effect.provideService(
                ChildProcessSpawner.ChildProcessSpawner,
                spawner
              )
            );

            const exit = yield* Effect.exit(runScopedExplore);
            const durationMs = Date.now() - startedAt;
            if (Exit.isFailure(exit)) {
              const message = String(exit.cause);
              yield* emitExplore({
                durationMs,
                status: "error",
                summary: message,
              });
              return yield* missionError("invalid_transition", message);
            }

            const finalSummary = summaryText.trim() || "Exploration complete.";
            yield* emitExplore({
              durationMs,
              status: "completed",
              summary: finalSummary,
            });
            return {
              codedbActive,
              durationMs,
              summary: finalSummary,
              targetCwd,
            };
          });

        /**
         * The ACP tool call id this executor run belongs to, when the hub saw
         * the frame that announced it. Missing means this call is never
         * deduplicated, which is the safe direction: the receipt only protects
         * against a harness replaying one tool call.
         */
        const toolCallIdFor = (
          workspaceId: string,
          toolName: string,
          args: unknown
        ): string | undefined => {
          const toolCallId = leaderToolCalls.claim({
            argsJson: stableToolJson(args),
            toolName,
            workspaceId,
          });
          if (toolCallId === undefined) {
            // The call was announced but no id matched it, so this mutation runs
            // unguarded. That is the safe direction, but it must be visible:
            // silent degradation is how a replay guard stops protecting anyone.
            logFor("chat-hub").info({
              event: "tool.receipt.uncorrelated",
              detail:
                "No matching tool-call ID; mutation outcome is recorded separately.",
              toolName,
              workspaceId,
            });
          }
          return toolCallId;
        };

        const missionTools: MissionToolExecutor = {
          explore: runExploreSubagent,
          completeTask: (workerWorkspaceId, input) =>
            withToolReceipt({
              commandType: "complete_task",
              ledger: orchestrationStore,
              run: Effect.gen(function* completeTask() {
                const worker = yield* requireWorkspaceRow(workerWorkspaceId);
                if (worker.kind !== "worker") {
                  return yield* missionError(
                    "wrong_workspace_kind",
                    "complete_task is only available to a worker workspace"
                  );
                }
                return yield* scheduler.handleCompleteTask({
                  workerWorkspaceId,
                  summary: input.summary,
                  ...(input.outputJson === undefined
                    ? {}
                    : { outputJson: input.outputJson }),
                });
              }),
              scopeId: workerWorkspaceId,
              toolCallId: toolCallIdFor(
                workerWorkspaceId,
                "complete_task",
                input
              ),
            }),
          createMission,
          getMission: (workspaceId, missionId) =>
            Effect.gen(function* getMission() {
              yield* requireWorkspaceRow(workspaceId);
              const row = yield* Effect.orDie(
                historyStore.getWorkspaceRow(missionId)
              );
              return row !== null && row.kind === "mission" ? row : null;
            }),
          launchWorkers: (missionWorkspaceId, input) =>
            Effect.gen(function* launchWorkers() {
              const mission = yield* requireMission(missionWorkspaceId);
              if (mission.phase !== "build") {
                return yield* missionError(
                  "invalid_phase",
                  "launch_workers is only available once the Mission is building (Approve to Build → Max Parallel · Contract-First)"
                );
              }
              const activeRun = orchestrationStore.getActiveRun(mission.id);
              if (activeRun !== null) {
                return yield* missionError(
                  "invalid_transition",
                  `this Mission already has a ${activeRun.mode} orchestration run`
                );
              }
              const pending = yield* Effect.orDie(
                historyStore.getPendingMaxBuild(mission.id)
              );
              const tasks = input.tasks ?? pending?.tasks;
              if (tasks === undefined || tasks.length === 0) {
                return yield* missionError(
                  "invalid_transition",
                  "launch_workers has no Work Slices to start: approve this Mission to build in Max Parallel mode first, or pass `tasks`"
                );
              }
              const edges = input.edges ?? pending?.edges ?? [];
              const project = yield* requireProject(mission);
              // The freeze lands on the Mission branch before any worker
              // worktree is cut, so every worker starts from `HEAD` with the
              // shared contracts already on disk. It writes the same checkout
              // as the scheduler's merges and spec commits, so it holds the
              // Mission's worktree lock across the git commit.
              const frozen = yield* missionWorktreeLock(mission.id).withPermit(
                Effect.sync(() =>
                  commitMissionContractChanges({
                    missionBranch:
                      mission.branch ??
                      mission.baseBranch ??
                      project.defaultBranch ??
                      "main",
                    missionWorktreePath:
                      mission.worktreePath ?? project.rootPath,
                  })
                )
              );
              if (!frozen.ok) {
                return yield* missionError(
                  "contract_commit_failed",
                  frozen.message
                );
              }
              const run = yield* scheduler.startDagRun({
                contractSummary: input.contractSummary,
                edges,
                missionId: mission.id,
                mode: "max",
                tasks,
                ...(input.contractFiles === undefined
                  ? {}
                  : { contractFiles: input.contractFiles }),
              });
              const cleared = yield* applyMissionUpdate({
                pendingMaxBuild: null,
                workspaceId: mission.id,
              });
              maxBuildNudged.delete(mission.id);
              yield* broadcastMissionOrchestration(cleared);
              return {
                commitSha: frozen.commitSha,
                committed: frozen.committed,
                mission: cleared,
                runId: run.id,
                taskCount: tasks.length,
              } satisfies LaunchWorkersResult;
            }),
          listMissions: (planWorkspaceId) =>
            Effect.gen(function* listMissions() {
              const plan = yield* requireWorkspaceRow(planWorkspaceId);
              return yield* Effect.orDie(
                historyStore.listProjectWorkspaces(plan.projectId)
              ).pipe(
                Effect.map((rows) =>
                  rows.filter((row) => row.kind === "mission")
                )
              );
            }),
          manageTask: (missionWorkspaceId, input) =>
            withToolReceipt({
              commandType: "manage_task",
              ledger: orchestrationStore,
              run: Effect.gen(function* manageTask() {
                const mission = yield* requireMission(missionWorkspaceId);
                return yield* scheduler.handleManageTask({
                  action: input.action,
                  missionId: mission.id,
                  taskId: input.taskId,
                  ...(input.reason === undefined
                    ? {}
                    : { reason: input.reason }),
                  ...(input.subtasks === undefined
                    ? {}
                    : { subtasks: input.subtasks }),
                });
              }),
              scopeId: missionWorkspaceId,
              toolCallId: toolCallIdFor(
                missionWorkspaceId,
                "manage_task",
                input
              ),
            }),
          messageLeader: (workerWorkspaceId, input) =>
            Effect.gen(function* messageLeader() {
              const worker = yield* requireWorkspaceRow(workerWorkspaceId);
              if (worker.kind !== "worker") {
                return yield* missionError(
                  "wrong_workspace_kind",
                  "message_leader is only available to a worker workspace"
                );
              }
              return yield* scheduler.handleMessageLeader({
                kind: input.kind,
                message: input.message,
                workerWorkspaceId,
              });
            }),
          messageWorker: (missionWorkspaceId, input) =>
            withToolReceipt({
              commandType: "message_worker",
              ledger: orchestrationStore,
              run: Effect.gen(function* messageWorker() {
                const mission = yield* requireMission(missionWorkspaceId);
                return yield* scheduler.handleMessageWorker({
                  message: input.message,
                  missionId: mission.id,
                  taskId: input.taskId,
                  ...(input.mode === undefined ? {} : { mode: input.mode }),
                });
              }),
              scopeId: missionWorkspaceId,
              toolCallId: toolCallIdFor(
                missionWorkspaceId,
                "message_worker",
                input
              ),
            }),
          orchestrationStatus: (missionWorkspaceId) =>
            Effect.gen(function* orchestrationStatus() {
              yield* requireMission(missionWorkspaceId);
              return buildOrchestrationStatusReport(
                scheduler.snapshotForMission(missionWorkspaceId)
              );
            }),
          transitionMission,
          updateTodos: (workerWorkspaceId, input) =>
            Effect.gen(function* updateTodos() {
              const worker = yield* requireWorkspaceRow(workerWorkspaceId);
              if (worker.kind !== "worker") {
                return yield* missionError(
                  "wrong_workspace_kind",
                  "update_todos is only available to a worker workspace"
                );
              }
              return yield* scheduler.updateWorkerTodos({
                todos: input.todos,
                workerWorkspaceId,
              });
            }),
        };

        const settings = createSettingsSurface({
          applyRoleConfig,
          broadcastInstallUpdated: (event) => broadcast(event),
          emitWorkspaceConfigSnapshot,
          harnessIdFor,
          harnesses,
          hasActiveTurn: (workspaceId) => activeTurns.has(workspaceId),
          historyStore,
          installer: harnessInstaller,
          overridesProfileFor,
          stageProfileSync: (workspaceId) => {
            pendingProfileSync.add(workspaceId);
          },
          withSpawner,
        });

        const startUserTurn = (
          workspaceId: string,
          text: string
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* startUserTurn() {
            const dismissedGate = yield* dismissOpenGate(workspaceId).pipe(
              Effect.map((result) => result.dismissed),
              Effect.catch(() => Effect.succeed(undefined))
            );
            const promptPrefix =
              dismissedGate === undefined
                ? undefined
                : `[System Notice: The user sent this message instead of approving, which automatically dismissed the ${dismissedGate.label}. That approval gate is NO LONGER open. Address the user's message, and at the end of your reply clearly tell the user that the ${dismissedGate.label} is currently dismissed and ask whether they want to revise anything or have you re-open the gate (re-open it by actually calling the \`${dismissedGate.retriggerHint}\` MCP tool — never just print the call as text).]`;
            yield* startTurn(
              workspaceId,
              text,
              promptPrefix === undefined ? {} : { promptPrefix }
            );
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
              return startUserTurn(command.workspaceId, command.text);
            }
            case "chat.queue": {
              return Effect.gen(function* handleCommand() {
                if (!activeTurns.has(command.workspaceId)) {
                  // Idle workspace: leaving the message in the durable queue
                  // would strand it until some later turn, so run it now.
                  yield* startUserTurn(command.workspaceId, command.text);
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
              return Effect.gen(function* handleCommand() {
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
                const { workspaceId } = command;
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
              return Effect.gen(function* handleCommand() {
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
              return Effect.gen(function* handleCommand() {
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
              return Effect.gen(function* handleCommand() {
                // The startup pass may still be parking reviews with no turns.
                const opened = yield* Effect.promise(() =>
                  recoveryGate.waitBounded(RECOVERY_GATE_TIMEOUT_MS)
                );
                if (!opened) {
                  logFor("chat-hub").info({ event: "resume.barrier_timeout" });
                }
                const interrupted = yield* Effect.orDie(
                  historyStore.listInterruptedWorkspaces()
                );
                const requested =
                  command.workspaceIds === undefined
                    ? null
                    : new Set(command.workspaceIds);
                const parkedReviewIds = new Set(
                  orchestrationStore
                    .parkedReviewWorkspaces()
                    .map((review) => review.workspaceId)
                    .filter((id) => requested === null || requested.has(id))
                );
                const targets = interrupted.filter(
                  ({ workspaceId }) =>
                    !parkedReviewIds.has(workspaceId) &&
                    (requested === null || requested.has(workspaceId))
                );
                logFor("chat-hub").info({
                  event: "workspace.resume",
                  workspaceIds: [
                    ...parkedReviewIds,
                    ...targets.map((target) => target.workspaceId),
                  ],
                });
                // A crashed worker turn means its orchestration attempt is
                // already settled, so replaying the continuation prompt into
                // the stale session only errors ("A turn is already running");
                // instead, collect the owning Missions and revive their wedged
                // runs with fresh attempts below. Explicitly named ids are
                // revival candidates too, so a wedged run can be resumed even
                // when no turn is left `interrupted` (healthy runs no-op).
                const missions = new Set([
                  ...parkedReviewIds,
                  ...(command.workspaceIds ?? []),
                ]);
                yield* Effect.forEach(
                  targets,
                  (info) =>
                    Effect.gen(function* handleCommand() {
                      if (activeTurns.has(info.workspaceId)) {
                        return;
                      }
                      const row = yield* Effect.orDie(
                        historyStore.getWorkspaceRow(info.workspaceId)
                      );
                      if (row?.kind === "worker") {
                        const parent = yield* Effect.orDie(
                          historyStore.getWorkspaceParentId(info.workspaceId)
                        );
                        if (parent !== null) {
                          missions.add(parent);
                        }
                        // The dead worker session is never resumed directly —
                        // a fresh attempt replaces it — so settle its stale
                        // turn, or every summary re-broadcasts it and the
                        // Resume All toast re-arms on each click.
                        yield* Effect.orDie(
                          historyStore.completeTurn(info.turnId, "cancelled")
                        );
                        return;
                      }
                      if (row?.kind === "mission" && row.phase === "verify") {
                        const review = orchestrationStore.interruptedReview(
                          row.id,
                          info.turnId
                        );
                        if (review !== null) {
                          logFor("chat-hub").info({
                            event: "review.resume_requested",
                            runId: review.runId,
                            interruptedTurnId: info.turnId,
                            workspaceId: row.id,
                          });
                          const project = yield* Effect.orDie(
                            requireProject(row)
                          );
                          yield* Effect.orDie(
                            launchVerifyTurn(row, project, {
                              resumeTurnId: info.turnId,
                            })
                          );
                          return;
                        }
                      }
                      if (row?.kind === "mission") {
                        // Healthy runs no-op; a wedged run revives below.
                        missions.add(row.id);
                      }
                      yield* startTurn(
                        info.workspaceId,
                        buildContinuationPrompt(info)
                      );
                    }),
                  { concurrency: "unbounded", discard: true }
                );
                for (const missionId of missions) {
                  yield* scheduler.resumeRun(missionId);
                }
                yield* emitInterruptedSummary();
              });
            }
            case "chat.cancel": {
              return Effect.gen(function* handleCommand() {
                // A human cancel of a worker turn is a decision, not a worker
                // defect: remember it so the turn stop is not scored as one.
                if (
                  dagScheduler?.isWorkerWorkspace(command.workspaceId) === true
                ) {
                  userCancels.add(command.workspaceId);
                }
                yield* requestCancel(command.workspaceId);
              });
            }
            case "workspace.setConfig": {
              return Effect.gen(function* handleCommand() {
                const { workspaceId, configId, value } = command;
                // A config change pins the workspace: stop any pending idle
                // eviction while the live session is updated.
                yield* cancelIdleEviction(workspaceId);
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
                // Live config applied: restart the idle eviction countdown.
                yield* scheduleIdleEviction(workspaceId);
                if (updated.length > 0) {
                  yield* applyConfigOptions(workspaceId, updated);
                  return;
                }
                logFor("chat-hub").warn({
                  event: "set_config_option.no_options",
                  workspaceId,
                  configId,
                });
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
              return Effect.gen(function* handleCommand() {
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
                logFor("chat-hub").info({
                  event: "harness.selected",
                  workspaceId,
                  from: previous,
                  to: harnessId,
                });
                yield* emitWorkspaceConfigSnapshot(workspaceId);
              });
            }
            case "workspace.resetToProfile": {
              return Effect.gen(function* handleCommand() {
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
              return Effect.gen(function* handleCommand() {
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
                    logFor("chat-hub").info({
                      event: "permission.replay",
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
                const subscribedRow = yield* Effect.orDie(
                  historyStore.getWorkspaceRow(command.workspaceId)
                );
                if (
                  subscribedRow !== null &&
                  subscribedRow.kind === "mission"
                ) {
                  yield* broadcastMissionOrchestration(subscribedRow);
                }
              });
            }
            case "mission.action": {
              return Effect.gen(function* handleCommand() {
                const outcome = yield* missionAction(
                  command.workspaceId,
                  command.action,
                  {
                    ...(command.mode === undefined
                      ? {}
                      : { mode: command.mode }),
                    ...(command.baseBranch === undefined
                      ? {}
                      : { baseBranch: command.baseBranch }),
                    ...(command.commit === undefined
                      ? {}
                      : { commit: command.commit }),
                    ...(command.commitMessage === undefined
                      ? {}
                      : { commitMessage: command.commitMessage }),
                  }
                ).pipe(
                  Effect.catch((error: MissionError) =>
                    Effect.gen(function* outcome() {
                      logFor("chat-hub").warn({
                        event: "mission.action.failed",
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
              logFor("chat-hub").info({
                event: "permission.reply",
                permissionId: command.permissionId,
                optionId: command.optionId,
                found: entry !== undefined,
                claimed: entry?.claimed ?? false,
              });
              if (entry !== undefined && !entry.claimed) {
                entry.claimed = true;
                return Effect.gen(function* handleCommand() {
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
                  yield* scheduler.handleWatchdogPermissionWait(
                    entry.workspaceId,
                    false
                  );
                  yield* broadcast({
                    type: "workspace.status",
                    workspaceId: entry.workspaceId,
                    status: "streaming",
                  });
                });
              }
              return Effect.void;
            }
            case "terminal.input": {
              return Effect.ignore(
                terminalManager.writeInput(command.terminalId, command.data)
              );
            }
            case "terminal.resize": {
              return Effect.ignore(
                terminalManager.resize(
                  command.terminalId,
                  command.cols,
                  command.rows
                )
              );
            }
          }
        };

        // Phase 2 restart recovery: reconcile worker attempts a crash left
        // `running`, re-emit their DAG snapshots, and resume ready scheduling.
        // `recoveryGate` opens once this finishes, so a resume that arrives
        // mid-recovery waits instead of racing the repairs.
        yield* Effect.forkIn(hubScope)(
          Effect.gen(function* runStartupRecovery() {
            yield* Effect.catchCause(
              scheduler.recoverActiveRunsOnStartup(),
              (cause) =>
                Effect.sync(() => {
                  logFor("chat-hub").error({
                    event: "startup-recovery.failed",
                    cause: String(cause),
                  });
                })
            );
          }).pipe(
            // A defect must not leave the gate shut forever: every waiter
            // would hang. Opening is idempotent, so the guarantee costs nothing.
            Effect.onExit(() => Effect.sync(() => recoveryGate.open())),
            Effect.andThen(emitInterruptedSummary())
          )
        );
        // Silence is the only watchdog trigger without an ACP event, so one
        // clean interval sweeps every live worker attempt; forking on the hub
        // scope stops the timer with the server.
        //
        // The same tick reaps attempts whose worker went silent past its
        // deadline, so a crashed worker never holds a task's only attempt slot.
        // Each half is caught on its own: one defect must not stop the timer.
        yield* Effect.forkIn(hubScope)(
          Effect.forever(
            Effect.gen(function* watchdogSweep() {
              yield* Effect.sleep(Duration.millis(WATCHDOG_SWEEP_INTERVAL_MS));
              yield* Effect.catchCause(
                Effect.gen(function* reapStale() {
                  yield* scheduler.drainReviewHandoffs();
                  const outcome = reapStaleAttempts(orchestrationStore);
                  if (outcome.reaped.length === 0) {
                    return;
                  }
                  logFor("chat-hub").info({
                    event: "attempts.reaped",
                    attempts: outcome.reaped.map((reaped) => reaped.attemptId),
                  });
                  // The reap only settles the rows; the scheduler stops the
                  // harness, releases the workspace, records the death,
                  // reschedules, and wakes the Leader when the task is wedged.
                  yield* scheduler.handleReapedAttempts(outcome.reaped);
                }),
                (cause) =>
                  Effect.sync(() => {
                    logFor("chat-hub").error({
                      event: "attempt-reaper.failed",
                      cause: String(cause),
                    });
                  })
              );
              yield* Effect.catchCause(scheduler.sweepInactivity(), (cause) =>
                Effect.sync(() => {
                  logFor("chat-hub").error({
                    event: "watchdog-sweep.failed",
                    cause: String(cause),
                  });
                })
              );
            })
          )
        );
        // Worker worktrees are deleted as attempts settle, but a crash can
        // leave a directory behind with nothing pointing at it. One sweep at
        // boot reaps those, and an hourly one keeps a long-lived server tidy.
        const sweepWorktrees = (): Effect.Effect<void> =>
          Effect.gen(function* sweepWorktrees() {
            const projects = yield* Effect.orDie(historyStore.listProjects());
            for (const project of projects) {
              const outcome = sweepOrphanedWorktrees({
                projectRoot: project.rootPath,
                store: orchestrationStore,
                workersRoot: workerWorktreesRoot(project.rootPath),
              });
              if (outcome.removed.length > 0) {
                logFor("chat-hub").info({
                  event: "worktrees.swept",
                  projectRoot: project.rootPath,
                  removed: outcome.removed,
                });
              }
            }
          }).pipe(
            Effect.catchCause((cause) =>
              Effect.sync(() => {
                logFor("chat-hub").error({
                  event: "worktree-sweep.failed",
                  cause: String(cause),
                });
              })
            )
          );
        yield* Effect.forkIn(hubScope)(sweepWorktrees());
        yield* Effect.forkIn(hubScope)(
          Effect.forever(
            Effect.gen(function* worktreeSweep() {
              yield* Effect.sleep(Duration.millis(WORKTREE_SWEEP_INTERVAL_MS));
              yield* sweepWorktrees();
            })
          )
        );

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
          listRegistryHarnesses: settings.listRegistryHarnesses,
          registerHarness: settings.registerHarness,
          unregisterHarness: settings.unregisterHarness,
          installHarness: settings.installHarness,
          uninstallHarness: settings.uninstallHarness,
          verifyHarness: settings.verifyHarness,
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
