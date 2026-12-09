/**
 * Pure, zero-DB per-attempt health tracker for Phase 2 inner orchestration.
 * Nothing here touches SQLite, Effect, or the harness layer: `ChatHub` feeds
 * normalized tool/output events in, and the scheduler turns the returned
 * `WatchdogAlert` into an immediate `message_worker(..., mode: "steer")`.
 *
 * State is keyed by `attemptId`; the `workerWorkspaceId` and `taskId` are
 * carried through so a wake packet needs no extra lookup. Events for an
 * unregistered attempt are ignored instead of throwing, because the hub sees
 * every ACP session and only some of them are orchestration workers.
 */

export type WatchdogTriggerReason =
  | "consecutive_command_failures"
  | "same_file_edit_streak"
  | "inactivity"
  | "out_of_scope_edits";

export interface WatchdogThresholds {
  /** Failing `execute`/bash calls in a row before the worker is steered. */
  readonly consecutiveCommandFailures: number;
  /** Repeated edits to the same file before the worker is steered. */
  readonly sameFileEditStreak: number;
  /** Silence (ms) before the worker is considered stuck. */
  readonly inactivityMs: number;
  /**
   * A pending tool pauses the inactivity timer (a running command is
   * activity, not silence) until it has been pending this long.
   */
  readonly longRunningToolMs: number;
  /** Edits outside the task's `ownedPaths` before the worker is steered. */
  readonly outOfScopeEdits: number;
  /** Minimum gap (ms) between two alerts of one attempt. */
  readonly cooldownMs: number;
}

export const DEFAULT_WATCHDOG_THRESHOLDS: WatchdogThresholds = {
  cooldownMs: 90_000,
  consecutiveCommandFailures: 3,
  inactivityMs: 90_000,
  longRunningToolMs: 600_000,
  outOfScopeEdits: 2,
  sameFileEditStreak: 5,
};

export interface WatchdogAlert {
  readonly attemptId: string;
  readonly taskId: string;
  readonly workerWorkspaceId: string;
  readonly reason: WatchdogTriggerReason;
  /** One-line machine-readable snapshot for the leader wake packet. */
  readonly snapshotAlert: string;
  /** Human-readable explanation shown to the Leader. */
  readonly summary: string;
  readonly recentErrors: readonly string[];
  readonly outOfScopePaths: readonly string[];
}

export interface WatchdogAttemptRegistration {
  readonly attemptId: string;
  readonly taskId: string;
  readonly workerWorkspaceId: string;
  /** Repo-relative POSIX prefixes this task may edit; empty means unscoped. */
  readonly ownedPaths?: readonly string[];
}

export interface WatchdogToolEvent {
  /** Correlates a `pending` tool with its `completed`/`failed` settle. */
  readonly toolCallId?: string;
  readonly toolKind?: string;
  readonly toolName?: string;
  readonly status: "pending" | "completed" | "failed";
  readonly filePaths?: readonly string[];
  readonly errorText?: string;
  readonly isWaitingForPermission?: boolean;
}

export interface StruggleWatchdogOptions {
  /** Injectable clock so cooldown and inactivity are deterministic in tests. */
  readonly now?: () => number;
  readonly thresholds?: Partial<WatchdogThresholds>;
}

interface AttemptRecord {
  readonly attemptId: string;
  readonly taskId: string;
  readonly workerWorkspaceId: string;
  readonly ownedPaths: readonly string[];
  lastActivityAt: number;
  isWaitingForPermission: boolean;
  /** Tool calls currently pending; a running command is not silence. */
  readonly pendingToolIds: Set<string>;
  /** When the oldest pending tool call started; null while none pending. */
  pendingSince: number | null;
  consecutiveCommandFailures: number;
  sameFileEditStreak: number;
  lastEditedPath: string | null;
  outOfScopeEdits: number;
  outOfScopePaths: string[];
  recentErrors: string[];
  /** Latched triggers: one alert per reason until a steer or real progress. */
  latchedReasons: Set<WatchdogTriggerReason>;
  lastAlertAt: number | undefined;
}

const PATH_SEPARATOR = "/";
const TRAILING_SLASHES = /\/+$/u;
const MAX_SNAPSHOT_ENTRIES = 5;

/** Tool kinds/names that run a command, mirroring `plan-whitelist.ts`. */
const SHELL_TOOL_KINDS = new Set(["command", "execute"]);
const SHELL_TOOL_NAMES = new Set(["bash", "execute", "run_command", "shell", "terminal"]);

/** Tool kinds/names that mutate a file, mirroring `plan-whitelist.ts`. */
const EDIT_TOOL_KINDS = new Set(["delete", "edit", "move"]);
const EDIT_TOOL_NAMES = new Set([
  "apply_patch",
  "create_file",
  "delete",
  "delete_file",
  "edit",
  "edit_file",
  "multi_edit",
  "patch",
  "remove_file",
  "replace_file_content",
  "search_replace",
  "write",
  "write_file",
  "write_to_file",
]);

const isShellTool = (toolKind: string, toolName: string): boolean =>
  SHELL_TOOL_KINDS.has(toolKind) || SHELL_TOOL_NAMES.has(toolName);

const isEditTool = (toolKind: string, toolName: string): boolean =>
  EDIT_TOOL_KINDS.has(toolKind) || EDIT_TOOL_NAMES.has(toolName);

/**
 * Normalizes a reported path to a relative POSIX path so `ownedPaths` prefixes
 * compare the same way they do in `dag-graph.ts`.
 */
const normalizePath = (rawPath: string): string => {
  const posix = rawPath.trim().replaceAll("\\", PATH_SEPARATOR);
  const relative = posix.startsWith("./") ? posix.slice(2) : posix;
  return relative.replace(TRAILING_SLASHES, "");
};

const normalizePaths = (rawPaths: readonly string[]): readonly string[] => {
  const normalized: string[] = [];
  for (const rawPath of rawPaths) {
    const candidate = normalizePath(rawPath);
    if (candidate.length > 0) {
      normalized.push(candidate);
    }
  }
  return normalized;
};

/** Same prefix semantics as `dag-graph.ts`: exact match or a nested segment. */
const isWithinOwnedPath = (candidatePath: string, ownedPaths: readonly string[]): boolean => {
  for (const ownedPath of ownedPaths) {
    if (candidatePath === ownedPath || candidatePath.startsWith(`${ownedPath}${PATH_SEPARATOR}`)) {
      return true;
    }
  }
  return false;
};

const pushBoundedEntry = (entries: string[], value: string): void => {
  const trimmed = value.trim();
  if (trimmed.length === 0) {
    return;
  }
  if (entries.includes(trimmed)) {
    return;
  }
  entries.push(trimmed);
  if (entries.length > MAX_SNAPSHOT_ENTRIES) {
    entries.shift();
  }
};

const createAttemptRecord = (
  registration: WatchdogAttemptRegistration,
  now: number,
): AttemptRecord => ({
  attemptId: registration.attemptId,
  consecutiveCommandFailures: 0,
  isWaitingForPermission: false,
  lastActivityAt: now,
  lastAlertAt: undefined,
  lastEditedPath: null,
  latchedReasons: new Set<WatchdogTriggerReason>(),
  outOfScopeEdits: 0,
  outOfScopePaths: [],
  ownedPaths: normalizePaths(registration.ownedPaths ?? []),
  pendingSince: null,
  pendingToolIds: new Set<string>(),
  recentErrors: [],
  sameFileEditStreak: 0,
  taskId: registration.taskId,
  workerWorkspaceId: registration.workerWorkspaceId,
});

const renderSnapshotAlert = (
  record: AttemptRecord,
  reason: WatchdogTriggerReason,
  idleMs: number,
): string =>
  [
    `reason=${reason}`,
    `attempt=${record.attemptId}`,
    `task=${record.taskId}`,
    `worker=${record.workerWorkspaceId}`,
    `cmd_failures=${record.consecutiveCommandFailures}`,
    `edit_streak=${record.sameFileEditStreak}`,
    `out_of_scope=${record.outOfScopeEdits}`,
    `idle_ms=${idleMs}`,
  ].join(" ");

const consecutiveFailureSummary = (record: AttemptRecord): string =>
  `Worker made ${record.consecutiveCommandFailures} failing command calls in a row.`;

const sameFileEditSummary = (record: AttemptRecord): string =>
  `Worker edited ${record.lastEditedPath ?? "one file"} ${record.sameFileEditStreak} times without a passing check.`;

const outOfScopeSummary = (record: AttemptRecord): string =>
  `Worker edited ${record.outOfScopeEdits} times outside its owned paths: ${record.outOfScopePaths.join(", ")}.`;

const inactivitySummary = (idleMs: number): string =>
  `Worker produced no activity for ${idleMs}ms.`;

const longRunningSummary = (pendingMs: number): string =>
  `A command has been running for ${pendingMs}ms with no output.`;

const buildAlert = (
  record: AttemptRecord,
  reason: WatchdogTriggerReason,
  summary: string,
  idleMs: number,
): WatchdogAlert => ({
  attemptId: record.attemptId,
  outOfScopePaths: [...record.outOfScopePaths],
  reason,
  recentErrors: [...record.recentErrors],
  snapshotAlert: renderSnapshotAlert(record, reason, idleMs),
  summary,
  taskId: record.taskId,
  workerWorkspaceId: record.workerWorkspaceId,
});

/**
 * Tracks one attempt's failure/edit/idle streaks and emits at most one alert
 * per trigger reason per attempt, and never more than one alert per
 * `cooldownMs`. `resetOnSteer` (Leader steered the worker) grants a fresh
 * budget; a passing command or resumed output only clears its own latch.
 */
export class StruggleWatchdog {
  private readonly attempts = new Map<string, AttemptRecord>();
  private readonly now: () => number;
  private readonly thresholds: WatchdogThresholds;

  constructor(options: StruggleWatchdogOptions = {}) {
    this.now = options.now ?? (() => Date.now());
    this.thresholds = { ...DEFAULT_WATCHDOG_THRESHOLDS, ...options.thresholds };
  }

  /** Starts (or restarts) tracking for a scheduler-allocated attempt. */
  readonly registerAttempt = (registration: WatchdogAttemptRegistration): void => {
    this.attempts.set(registration.attemptId, createAttemptRecord(registration, this.now()));
  };

  /** Stops tracking a finished or cancelled attempt. */
  readonly clearAttempt = (attemptId: string): void => {
    this.attempts.delete(attemptId);
  };

  /** Resumes the inactivity timer after output, a tool event, or a permission reply. */
  readonly recordOutputActivity = (attemptId: string): void => {
    const record = this.attempts.get(attemptId);
    if (record === undefined) {
      return;
    }
    this.markActivity(record);
  };

  /**
   * Pauses the inactivity timer while the worker blocks on a user or Leader
   * permission prompt; the wait itself is not struggle.
   */
  readonly setWaitingForPermission = (attemptId: string, waiting: boolean): void => {
    const record = this.attempts.get(attemptId);
    if (record === undefined) {
      return;
    }
    record.isWaitingForPermission = waiting;
    if (!waiting) {
      record.lastActivityAt = this.now();
    }
  };

  /** Fires `"inactivity"` once the attempt has been silent past the threshold. */
  readonly checkInactivity = (attemptId: string): WatchdogAlert | null => {
    const record = this.attempts.get(attemptId);
    if (record === undefined || record.isWaitingForPermission) {
      return null;
    }
    // A pending tool call is activity, not silence — a long build is not
    // struggle — until it outruns `longRunningToolMs`.
    if (record.pendingToolIds.size > 0 && record.pendingSince !== null) {
      const pendingMs = this.now() - record.pendingSince;
      if (pendingMs < this.thresholds.longRunningToolMs) {
        return null;
      }
      return this.raiseAlert(record, "inactivity", longRunningSummary(pendingMs));
    }
    const idleMs = this.now() - record.lastActivityAt;
    if (idleMs < this.thresholds.inactivityMs) {
      return null;
    }
    return this.raiseAlert(record, "inactivity", inactivitySummary(idleMs));
  };

  /** Feeds one normalized ACP tool event and returns an alert when it trips. */
  readonly recordToolEvent = (
    attemptId: string,
    event: WatchdogToolEvent,
  ): WatchdogAlert | null => {
    const record = this.attempts.get(attemptId);
    if (record === undefined) {
      return null;
    }

    this.markActivity(record);
    if (event.isWaitingForPermission !== undefined) {
      record.isWaitingForPermission = event.isWaitingForPermission;
    }
    if (event.status === "failed" && event.errorText !== undefined) {
      pushBoundedEntry(record.recentErrors, event.errorText);
    }
    this.trackPendingTool(record, event);
    if (event.status === "pending") {
      return null;
    }

    const toolKind = (event.toolKind ?? "").toLowerCase();
    const toolName = (event.toolName ?? "").toLowerCase();

    if (isShellTool(toolKind, toolName)) {
      return this.recordShellOutcome(record, event);
    }
    if (event.status === "completed" && isEditTool(toolKind, toolName)) {
      return this.recordEditOutcome(record, event);
    }
    return null;
  };

  /**
   * Clears every streak and latch after the Leader steered the worker, so the
   * next struggle episode can alert again immediately.
   */
  readonly resetOnSteer = (attemptId: string): void => {
    const record = this.attempts.get(attemptId);
    if (record === undefined) {
      return;
    }
    record.consecutiveCommandFailures = 0;
    record.sameFileEditStreak = 0;
    record.lastEditedPath = null;
    record.outOfScopeEdits = 0;
    record.outOfScopePaths.length = 0;
    record.latchedReasons.clear();
    record.lastAlertAt = undefined;
    record.lastActivityAt = this.now();
  };

  /**
   * Tracks which tool calls are pending by id, so repeated `pending` updates
   * of one call do not stack and every settle drains exactly its own entry.
   * Events without a `toolCallId` cannot be correlated and are ignored.
   */
  private readonly trackPendingTool = (
    record: AttemptRecord,
    event: WatchdogToolEvent,
  ): void => {
    if (event.toolCallId === undefined) {
      return;
    }
    if (event.status === "pending") {
      if (record.pendingToolIds.size === 0) {
        record.pendingSince = this.now();
      }
      record.pendingToolIds.add(event.toolCallId);
      return;
    }
    record.pendingToolIds.delete(event.toolCallId);
    if (record.pendingToolIds.size === 0) {
      record.pendingSince = null;
    }
  };

  private readonly markActivity = (record: AttemptRecord): void => {
    record.lastActivityAt = this.now();
    // A fresh activity burst starts a fresh idle episode.
    record.latchedReasons.delete("inactivity");
  };

  private readonly admitAlert = (record: AttemptRecord, reason: WatchdogTriggerReason): boolean => {
    if (record.latchedReasons.has(reason)) {
      return false;
    }
    const timestamp = this.now();
    if (
      record.lastAlertAt !== undefined &&
      timestamp - record.lastAlertAt < this.thresholds.cooldownMs
    ) {
      return false;
    }
    record.latchedReasons.add(reason);
    record.lastAlertAt = timestamp;
    return true;
  };

  private readonly raiseAlert = (
    record: AttemptRecord,
    reason: WatchdogTriggerReason,
    summary: string,
  ): WatchdogAlert | null => {
    if (!this.admitAlert(record, reason)) {
      return null;
    }
    return buildAlert(record, reason, summary, this.now() - record.lastActivityAt);
  };

  private readonly recordShellOutcome = (
    record: AttemptRecord,
    event: WatchdogToolEvent,
  ): WatchdogAlert | null => {
    if (event.status !== "failed") {
      // A completed command is the passing check that clears both iteration
      // counters, so the next struggle episode starts from zero.
      record.consecutiveCommandFailures = 0;
      record.sameFileEditStreak = 0;
      record.lastEditedPath = null;
      record.latchedReasons.delete("consecutive_command_failures");
      record.latchedReasons.delete("same_file_edit_streak");
      return null;
    }

    record.consecutiveCommandFailures += 1;
    if (record.consecutiveCommandFailures < this.thresholds.consecutiveCommandFailures) {
      return null;
    }
    return this.raiseAlert(
      record,
      "consecutive_command_failures",
      consecutiveFailureSummary(record),
    );
  };

  private readonly recordEditOutcome = (
    record: AttemptRecord,
    event: WatchdogToolEvent,
  ): WatchdogAlert | null => {
    const paths = normalizePaths(event.filePaths ?? []);
    if (paths.length === 0) {
      return null;
    }

    this.recordOutOfScopePaths(record, paths);

    const primaryPath = paths[0];
    if (record.lastEditedPath === primaryPath) {
      record.sameFileEditStreak += 1;
    } else {
      record.lastEditedPath = primaryPath;
      record.sameFileEditStreak = 1;
    }

    // Scope violations outrank repetitive editing when one edit trips both.
    if (record.outOfScopeEdits >= this.thresholds.outOfScopeEdits) {
      const outOfScopeAlert = this.raiseAlert(
        record,
        "out_of_scope_edits",
        outOfScopeSummary(record),
      );
      if (outOfScopeAlert) {
        return outOfScopeAlert;
      }
    }
    if (record.sameFileEditStreak < this.thresholds.sameFileEditStreak) {
      return null;
    }
    return this.raiseAlert(record, "same_file_edit_streak", sameFileEditSummary(record));
  };

  private readonly recordOutOfScopePaths = (
    record: AttemptRecord,
    paths: readonly string[],
  ): void => {
    if (record.ownedPaths.length === 0) {
      return;
    }
    for (const candidatePath of paths) {
      if (isWithinOwnedPath(candidatePath, record.ownedPaths)) {
        continue;
      }
      record.outOfScopeEdits += 1;
      pushBoundedEntry(record.outOfScopePaths, candidatePath);
    }
  };
}
