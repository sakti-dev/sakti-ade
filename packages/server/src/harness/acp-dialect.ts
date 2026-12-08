/**
 * Composable ACP dialect hooks (Ticket 05). One shared ACP client/session
 * engine talks to both `vibe-acp` and Antigravity (`agy acp`); everything that
 * genuinely differs between them lives here instead of in `ChatHub` branches.
 */

export type BuiltinAcpHarnessId = "vibe-acp" | "antigravity";
export type AcpHarnessId = BuiltinAcpHarnessId | (string & {});

/** `session/load` replays history; `session/resume` reattaches without it. */
export type ResumePreference = "load" | "resume";

/**
 * How conversation context is handed to a freshly opened session:
 * `first-turn-prefix` frames the first prompt, `meta-append` uses
 * `session/new._meta.antigravity.systemPrompt.append`.
 */
export type InstructionsDelivery = "first-turn-prefix" | "meta-append";

/** A raw ACP frame/notification payload, normalized by dialects. */
export type AcpFrameRecord = Record<string, unknown>;

export interface AcpDialect {
  readonly id: AcpHarnessId;
  /** Composer label, e.g. `Mistral Vibe` / `Antigravity`. */
  readonly label: string;
  readonly resumePreference: ResumePreference;
  readonly instructionsDelivery: InstructionsDelivery;
  /** `chat.steer` runs a concurrent prompt instead of `Interrupt & send`. */
  readonly promptSteers: boolean;
  /** `/compact` `usage_update` frames are pre-compaction noise. */
  readonly compactionUsageIsStale: boolean;
  /** Extra `initialize.clientCapabilities` (e.g. `elicitation`). */
  readonly clientCapabilities?: AcpFrameRecord;
  /** Rewrites vendor tool-call keys onto the canonical ACP spellings. */
  readonly normalizeToolUpdate?: (update: AcpFrameRecord) => AcpFrameRecord;
  /** A recoverable session loss (`session/new` retry, no user-visible error). */
  readonly sessionLost?: (message: string) => boolean;
  /** A poisoned session that must be replaced (never resumed). */
  readonly replacesPoisonedSession?: (message: string) => boolean;
  /** Maps a vendor auth failure onto an actionable sign-in message. */
  readonly unauthenticated?: {
    readonly code: number;
    readonly message: string;
  };
  /**
   * Prompt inactivity watchdog (ms): an active `session/prompt` that stops
   * receiving `session/update` notifications for this long (and is not
   * awaiting a permission/elicitation reply) fails with
   * `AcpConnectionError("prompt timed out due to inactivity")` so the hub
   * settles and recycles the connection instead of hanging forever.
   */
  readonly promptInactivityTimeoutMs?: number | undefined;
  /**
   * Post-settle continuation (Phase 5): unsolicited `agent_message_chunk` /
   * `tool_call` / `tool_call_update` frames (or a `session/request_permission`)
   * arriving for the live session after `session/prompt` resolved open a
   * continuation turn instead of being dropped.
   */
  readonly enablePostSettleContinuation?: boolean | undefined;
  /**
   * Deferred finalization (Phase 5): when `session/prompt` resolves normally
   * while background tools still run, `endTurn` waits until they reach a
   * terminal state (+ quiet debounce) instead of settling immediately.
   */
  readonly deferFinalizeForBackgroundWork?: boolean | undefined;
  /**
   * Safety bound (ms) for the post-settle hold: finalization happens at the
   * latest when this much time elapsed since the hold began.
   */
  readonly postSettleHoldTimeoutMs?: number | undefined;
  /**
   * True when a `tool_call` / `tool_call_update` frame describes a background
   * tool (detached command, daemon, subagent) that can outlive `session/prompt`.
   */
  readonly isBackgroundToolCall?:
    | ((update: AcpFrameRecord) => boolean)
    | undefined;
}

/** `_meta` key Antigravity uses for its tool-call security warnings. */
export const SECURITY_WARNING_META_KEY = "agy.security.warning";

export const ANTIGRAVITY_SIGN_IN_HINT =
  "Antigravity not signed in — run 'agy --login'";

const ANTIGRAVITY_SESSION_LOST_PATTERNS = [
  "Session not found",
  "Failed to rebuild agent",
  "Corrupted thought signature",
] as const;

const ANTIGRAVITY_POISONED_PATTERNS = [
  "MODEL_PLACEHOLDER_",
  "failed to construct executor: plan model not specified",
  "Corrupted thought signature",
] as const;

const includesAny = (message: string, patterns: readonly string[]): boolean =>
  patterns.some((pattern) => message.includes(pattern));

const asRecord = (value: unknown): AcpFrameRecord =>
  typeof value === "object" && value !== null ? (value as AcpFrameRecord) : {};

const readFirstString = (
  record: AcpFrameRecord,
  keys: readonly string[]
): string | undefined => {
  for (const key of keys) {
    const value = record[key];
    if (typeof value === "string" && value.length > 0) {
      return value;
    }
  }
  return undefined;
};

const ANTIGRAVITY_COMMAND_KEYS = [
  "command",
  "CommandLine",
  "command_line",
  "commandLine",
] as const;

const ANTIGRAVITY_CWD_KEYS = [
  "cwd",
  "Cwd",
  "WorkingDirectory",
  "working_dir",
  "workingDir",
] as const;

const ANTIGRAVITY_OUTPUT_KEYS = [
  "stdout",
  "combinedOutput",
  "combined_output",
] as const;

const readExitCode = (
  update: AcpFrameRecord,
  rawOutput: AcpFrameRecord
): number | undefined => {
  const camelCase = update["exitCode"] ?? rawOutput["exitCode"];
  if (typeof camelCase === "number") {
    return camelCase;
  }
  const snakeCase = rawOutput["exit_code"];
  return typeof snakeCase === "number" ? snakeCase : undefined;
};

/**
 * Normalizes Antigravity tool frames onto canonical ACP keys:
 * `CommandLine` → `command`, `Cwd`/`WorkingDirectory` → `cwd`,
 * `combinedOutput` → `stdout`, `exit_code` → `exitCode`, and
 * `kind: "execute"` → `toolName: "execute"`.
 */
const normalizeAntigravityToolUpdate = (
  update: AcpFrameRecord
): AcpFrameRecord => {
  const rawInput = asRecord(update.rawInput);
  const rawOutput = asRecord(update.rawOutput);
  const command =
    readFirstString(rawInput, ANTIGRAVITY_COMMAND_KEYS) ??
    readFirstString(update, ANTIGRAVITY_COMMAND_KEYS);
  const cwd =
    readFirstString(rawInput, ANTIGRAVITY_CWD_KEYS) ??
    readFirstString(update, ANTIGRAVITY_CWD_KEYS);
  const stdout =
    readFirstString(rawOutput, ANTIGRAVITY_OUTPUT_KEYS) ??
    readFirstString(update, ANTIGRAVITY_OUTPUT_KEYS);
  const exitCode = readExitCode(update, rawOutput);
  const kind = typeof update.kind === "string" ? update.kind : undefined;

  return {
    ...update,
    ...(kind === "execute" ? { name: "execute" } : {}),
    ...(command === undefined && cwd === undefined
      ? {}
      : {
          rawInput: {
            ...rawInput,
            ...(command === undefined ? {} : { command }),
            ...(cwd === undefined ? {} : { cwd }),
          },
        }),
    ...(stdout === undefined && exitCode === undefined
      ? {}
      : {
          rawOutput: {
            ...rawOutput,
            ...(stdout === undefined ? {} : { stdout }),
            ...(exitCode === undefined ? {} : { exitCode }),
          },
        }),
  };
};

/**
 * Antigravity background-work markers: a command carrying `WaitMsBeforeAsync`
 * runs detached from the prompt response (the agent replies when it
 * finishes), explicit background/daemon flags mark never-self-terminating
 * work, and subagent launch/control titles outlive the prompt as well.
 */
const ANTIGRAVITY_BACKGROUND_FLAG_KEYS = [
  "isBackground",
  "background",
  "runInBackground",
  "run_in_background",
  "IsDaemon",
] as const;

const ANTIGRAVITY_SUBAGENT_PATTERN = /subagent|send_message|manage_subagents/iu;

/**
 * Classifies Antigravity `tool_call` / `tool_call_update` frames as background
 * work. Foreground tools (plain `kind: "execute"` commands without any
 * background marker) are NOT matched, so they never defer finalization.
 */
const isAntigravityBackgroundToolCall = (update: AcpFrameRecord): boolean => {
  const sessionUpdate = update.sessionUpdate;
  if (sessionUpdate !== "tool_call" && sessionUpdate !== "tool_call_update") {
    return false;
  }
  const rawInput = asRecord(update.rawInput);
  if (typeof rawInput.WaitMsBeforeAsync === "number") {
    return true;
  }
  for (const key of ANTIGRAVITY_BACKGROUND_FLAG_KEYS) {
    if (rawInput[key] === true) {
      return true;
    }
  }
  const title = typeof update.title === "string" ? update.title : "";
  const name = typeof update.name === "string" ? update.name : "";
  const toolName = typeof update.toolName === "string" ? update.toolName : "";
  return (
    ANTIGRAVITY_SUBAGENT_PATTERN.test(title) ||
    ANTIGRAVITY_SUBAGENT_PATTERN.test(name) ||
    ANTIGRAVITY_SUBAGENT_PATTERN.test(toolName)
  );
};

/** `vibe-acp` (Mistral Vibe): one turn at a time, `session/load` replay. */
export const vibeDialect: AcpDialect = {
  compactionUsageIsStale: false,
  id: "vibe-acp",
  instructionsDelivery: "first-turn-prefix",
  label: "Mistral Vibe",
  promptSteers: false,
  resumePreference: "load",
};

/**
 * Antigravity (`agy acp >= 1.5.5`): resume-based reattach, standing
 * instructions through `_meta`, elicitation forms, concurrent steering, and
 * stale compaction usage.
 */
export const antigravityDialect: AcpDialect = {
  clientCapabilities: { elicitation: { form: {} } },
  compactionUsageIsStale: true,
  deferFinalizeForBackgroundWork: true,
  enablePostSettleContinuation: true,
  id: "antigravity",
  instructionsDelivery: "meta-append",
  isBackgroundToolCall: isAntigravityBackgroundToolCall,
  label: "Antigravity",
  normalizeToolUpdate: normalizeAntigravityToolUpdate,
  postSettleHoldTimeoutMs: 30 * 60 * 1000,
  promptInactivityTimeoutMs: 15 * 60 * 1000,
  promptSteers: true,
  replacesPoisonedSession: (message) =>
    includesAny(message, ANTIGRAVITY_POISONED_PATTERNS),
  resumePreference: "resume",
  sessionLost: (message) =>
    includesAny(message, ANTIGRAVITY_SESSION_LOST_PATTERNS),
  unauthenticated: { code: -32_000, message: ANTIGRAVITY_SIGN_IN_HINT },
};

export const ACP_DIALECTS: Record<BuiltinAcpHarnessId, AcpDialect> = {
  antigravity: antigravityDialect,
  "vibe-acp": vibeDialect,
};

export const ACP_HARNESS_IDS: readonly BuiltinAcpHarnessId[] = [
  "vibe-acp",
  "antigravity",
];

export const isAcpHarnessId = (value: unknown): value is BuiltinAcpHarnessId =>
  value === "vibe-acp" || value === "antigravity";

/** Dialect for a harness id, falling back to `vibe-acp` for unknown ids. */
export const dialectForHarnessId = (
  harnessId: string | null | undefined
): AcpDialect =>
  isAcpHarnessId(harnessId) ? ACP_DIALECTS[harnessId] : vibeDialect;

/** Extracts `_meta["agy.security.warning"]` from a permission/tool payload. */
export const extractSecurityWarning = (params: unknown): string | undefined => {
  const record = asRecord(params);
  const meta = asRecord(record._meta);
  const warning = meta[SECURITY_WARNING_META_KEY];
  if (typeof warning === "string" && warning.trim().length > 0) {
    return warning;
  }
  const toolCallMeta = asRecord(asRecord(record.toolCall)._meta);
  const nestedWarning = toolCallMeta[SECURITY_WARNING_META_KEY];
  return typeof nestedWarning === "string" && nestedWarning.trim().length > 0
    ? nestedWarning
    : undefined;
};

/**
 * Maps a harness error onto the actionable dialect message when it is an auth
 * failure (Antigravity answers `-32000 Authentication required`).
 */
export const mapHarnessError = (
  dialect: AcpDialect,
  error: { readonly message: string; readonly code?: number | undefined }
): { readonly message: string; readonly signInRequired: boolean } => {
  const auth = dialect.unauthenticated;
  if (auth === undefined) {
    return { message: error.message, signInRequired: false };
  }
  const isAuthCode = error.code === auth.code;
  const isAuthMessage = /authenticat|sign in|not signed in|unauthoriz/iu.test(
    error.message
  );
  if (isAuthCode || isAuthMessage) {
    return { message: auth.message, signInRequired: true };
  }
  return { message: error.message, signInRequired: false };
};

/** True when a failure means the stored session must be replaced. */
export const isRecoverableSessionLoss = (
  dialect: AcpDialect,
  message: string
): boolean =>
  dialect.sessionLost?.(message) === true ||
  dialect.replacesPoisonedSession?.(message) === true;
