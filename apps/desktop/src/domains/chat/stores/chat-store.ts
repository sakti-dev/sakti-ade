import type {
  ConfigOptionDto,
  ExploreUpdateEvent,
  HarnessAvailabilityDto,
  HarnessInstallUpdatedEvent,
  HarnessStartupPhase,
  QueuedMessageDto,
  ServerEvent,
  TurnSummaryDto,
  WorkspaceConfigSelection,
  WorkspaceStatus,
} from "@sakti-code/server";
import { createMemo, createSignal, flush } from "solid-js";

import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import { createLogger } from "~/shared/lib/logger";
import { fetchHarnesses } from "~/shared/lib/server-api";
import type { WsClient } from "~/shared/lib/ws-client";

const chatLogger = createLogger({ domain: "CHAT", module: "chat-store" });
import { classifyToolCategory } from "../components/tools/tool-line-model";
import type { MessagePart, Turn, UIMessage } from "../types";
import {
  enqueuePermission,
  permissionQueue,
  removePermission,
  setInterrupted,
} from "./notification-queue-store";
import type { QueuedPermission } from "./notification-queue-store";
import { createSessionStore } from "./session-store";
import type { SessionStore } from "./session-store";

export type ChatRole = "user" | "agent";
export type PermissionMode = "ask" | "accept_edits" | "full_access";

export interface ChatMessage {
  id: string;
  role: ChatRole;
  content: string;
}

const DRAFT_KEY_PREFIX = "sakti-code:draft:";
const DEFAULT_PAGE_LIMIT = 50;
const SQLITE_UTC_DATETIME_RE =
  /^\d{4}-\d{2}-\d{2} \d{2}:\d{2}:\d{2}(?:\.\d+)?$/;

const parseServerTimestamp = (
  value: string | null | undefined
): number | null => {
  if (!value) {
    return null;
  }
  const normalized = SQLITE_UTC_DATETIME_RE.test(value)
    ? `${value.replace(" ", "T")}Z`
    : value;
  const parsed = Date.parse(normalized);
  return Number.isFinite(parsed) ? parsed : null;
};

const EXAMPLE_THREAD: ChatMessage[] = [
  {
    id: "example-user-1",
    role: "user",
    content:
      "Simplify the session store so each workspace only tracks active threads without nested tab state.",
  },
  {
    id: "example-agent-1",
    role: "agent",
    content:
      "Removed the nested tab hierarchy in src/stores/session.ts. Each workspace now maps directly to its active session ID, cutting store subscriptions in half.",
  },
];

// Active-only renderer RAM: only the currently active workspace's turns live here.
const activeSessionStore = createSessionStore();

const [threadsByScope, setThreadsByScope] = createSignal<
  Record<string, ChatMessage[]>
>({});
const [nextMessageNumber, setNextMessageNumber] = createSignal(1);
const [workspaceStatus, setWorkspaceStatus] = createSignal<
  Record<string, WorkspaceStatus>
>({});
export interface ExploreStreamState {
  readonly codedbActive: boolean;
  readonly durationMs?: number;
  readonly exploreId: string;
  readonly harnessLabel: string;
  readonly modelLabel?: string;
  readonly parts: MessagePart[];
  readonly status: "running" | "completed" | "error";
  readonly summary?: string;
  readonly targetCwd: string;
  readonly task: string;
  readonly toolCallId?: string;
}

const [workspaceHarnessPhase, setWorkspaceHarnessPhase] = createSignal<
  Record<string, { harnessId: string; phase: HarnessStartupPhase } | undefined>
>({});
const [exploreStreams, setExploreStreams] = createSignal<
  Record<string, ExploreStreamState>
>({});

const applyExplorePart = (
  parts: readonly MessagePart[],
  event: ExploreUpdateEvent
): MessagePart[] => {
  const { payload } = event;
  if (payload === undefined) {
    return [...parts];
  }
  if (payload.kind === "text") {
    const last = parts.at(-1);
    if (last?.type === "text") {
      return [
        ...parts.slice(0, -1),
        { ...last, text: `${last.text}${payload.text}` },
      ];
    }
    return [...parts, { text: payload.text, type: "text" }];
  }
  if (payload.kind === "thinking") {
    const last = parts.at(-1);
    if (last?.type === "thinking") {
      return [
        ...parts.slice(0, -1),
        {
          ...last,
          text: `${last.text}${payload.text}`,
          ...(event.settled === true ? { endedAt: Date.now() } : {}),
        },
      ];
    }
    return [
      ...parts,
      {
        startedAt: Date.now(),
        text: payload.text,
        type: "thinking",
        ...(event.settled === true ? { endedAt: Date.now() } : {}),
      },
    ];
  }
  if (payload.kind === "tool_call") {
    const mappedStatus =
      payload.status === "completed"
        ? ("done" as const)
        : payload.status === "error"
          ? ("error" as const)
          : ("running" as const);
    const resultStr =
      typeof payload.output === "string"
        ? payload.output
        : payload.output === undefined
          ? undefined
          : JSON.stringify(payload.output);
    const nextPart: Extract<MessagePart, { type: "tool_call" }> = {
      details: {
        ...(payload.toolKind === undefined
          ? {}
          : { acpKind: payload.toolKind }),
        ...(payload.locations === undefined
          ? {}
          : { locations: payload.locations }),
        ...(payload.title === undefined ? {} : { title: payload.title }),
      },
      input: payload.rawInput ?? {},
      ...(resultStr === undefined ? {} : { result: resultStr }),
      status: mappedStatus,
      toolCallId: payload.toolCallId,
      toolName: payload.toolName ?? payload.title ?? "tool",
      type: "tool_call",
    };
    const idx = parts.findIndex(
      (p) => p.type === "tool_call" && p.toolCallId === payload.toolCallId
    );
    if (idx !== -1) {
      return parts.map((p, i) => (i === idx ? nextPart : p));
    }
    return [...parts, nextPart];
  }
  return [...parts];
};

const handleExploreUpdate = (event: ExploreUpdateEvent): void => {
  const key = event.toolCallId ?? event.exploreId;
  flush(() => {
    setExploreStreams((prev) => {
      const existing = prev[key];
      const nextParts = applyExplorePart(existing?.parts ?? [], event);
      return {
        ...prev,
        [key]: {
          codedbActive: event.codedbActive,
          ...(event.durationMs === undefined
            ? existing?.durationMs === undefined
              ? {}
              : { durationMs: existing.durationMs }
            : { durationMs: event.durationMs }),
          exploreId: event.exploreId,
          harnessLabel: event.harnessLabel,
          ...(event.modelLabel === undefined
            ? existing?.modelLabel === undefined
              ? {}
              : { modelLabel: existing.modelLabel }
            : { modelLabel: event.modelLabel }),
          parts: nextParts,
          status: event.status,
          ...(event.summary === undefined
            ? existing?.summary === undefined
              ? {}
              : { summary: existing.summary }
            : { summary: event.summary }),
          targetCwd: event.targetCwd,
          task: event.task,
          ...(event.toolCallId === undefined
            ? {}
            : { toolCallId: event.toolCallId }),
        },
      };
    });
  });
};

const exploreStreamFor = (
  toolCallId: string,
  task?: string
): ExploreStreamState | undefined => {
  const map = exploreStreams();
  if (map[toolCallId] !== undefined) {
    return map[toolCallId];
  }
  if (task !== undefined && task.length > 0) {
    return Object.values(map).find((entry) => entry.task === task);
  }
  return undefined;
};
const [permissionMode, setPermissionModeSignal] = createSignal<PermissionMode>(
  (typeof localStorage !== "undefined" &&
    (localStorage.getItem(
      "sakti-code:permission-mode"
    ) as PermissionMode | null)) ||
    "ask"
);

const syncPermissionModeToServer = (
  workspaceId: string,
  mode: PermissionMode
): void => {
  const config = workspaceConfigByWorkspace()[workspaceId];
  const value =
    config === undefined
      ? mode
      : (acpModeValueFor(mode, config.configOptions) ?? mode);
  if (config !== undefined && config.selected.mode === value) {
    return;
  }
  chatLogger.info("permission_mode_sync", { mode, workspaceId });
  activeWsClient?.send({
    type: "workspace.setConfig",
    workspaceId,
    configId: "mode",
    value,
  });
};

const setPermissionMode = (mode: PermissionMode): void => {
  flush(() => {
    setPermissionModeSignal(mode);
  });
  if (typeof localStorage !== "undefined") {
    localStorage.setItem("sakti-code:permission-mode", mode);
  }
  // Always push the client's permission mode to the server so `full_access`
  // takes effect even before `workspace.config` arrives or when the harness
  // has no ACP `mode` option.
  syncPermissionModeToServer(scopeKey(), mode);
};
const [hasMoreTurns, setHasMoreTurns] = createSignal(false);
const [oldestSeq, setOldestSeq] = createSignal<number | null>(null);
const [queuedMessagesByWorkspace, setQueuedMessagesByWorkspace] = createSignal<
  Record<string, readonly QueuedMessageDto[]>
>({});

/** Live composer config from ACP `configOptions`, per workspace. */
export interface WorkspaceConfigState {
  configOptions: readonly ConfigOptionDto[];
  selected: WorkspaceConfigSelection;
  /** Harness the workspace runs on; drives the composer Harness chip. */
  harnessId: string;
  /** Steer vs Interrupt & send for queued prompts. */
  promptSteers: boolean;
  /** True when the workspace pinned its own Harness/Model/Thinking. */
  overridesProfile: boolean;
}

/** Coalesced ACP context usage (`null` = unknown), per workspace. */
export interface WorkspaceUsageState {
  used: number | null;
  size: number | null;
}

const [workspaceConfigByWorkspace, setWorkspaceConfigByWorkspace] =
  createSignal<Record<string, WorkspaceConfigState>>({});
/** Registered harnesses from `GET /harnesses` (composer Harness selector). */
const [harnesses, setHarnesses] = createSignal<
  readonly HarnessAvailabilityDto[]
>([]);

/** Subscriber to live managed-install progress (Providers settings cards). */
type HarnessInstallListener = (event: HarnessInstallUpdatedEvent) => void;
const [harnessInstallListeners, setHarnessInstallListeners] = createSignal<
  readonly HarnessInstallListener[]
>([]);

/**
 * Registers a `harness.install.updated` listener; the returned function
 * removes it again. The Providers store uses this to patch `installState`
 * live and refresh `/harnesses` once a terminal state lands.
 */
const onHarnessInstallUpdated = (
  listener: HarnessInstallListener
): (() => void) => {
  setHarnessInstallListeners((prev) => [...prev, listener]);
  return () => {
    setHarnessInstallListeners((prev) =>
      prev.filter((registered) => registered !== listener)
    );
  };
};
/** Set when `agy` answers `-32000 Authentication required`. */
const [signInRequired, setSignInRequired] = createSignal(false);
const [workspaceUsageByWorkspace, setWorkspaceUsageByWorkspace] = createSignal<
  Record<string, WorkspaceUsageState>
>({});

/**
 * Maps the client permission mode onto the ACP `mode` option offered by the
 * current harness (`vibe-acp` and `agy` spell the values differently).
 */
const ACP_MODE_CANDIDATES: Record<PermissionMode, readonly string[]> = {
  ask: ["ask", "default", "plan"],
  accept_edits: ["accept_edits", "accept-edits", "acceptEdits"],
  full_access: ["full_access", "full-access", "fullAccess", "auto", "yolo"],
};

const acpModeValueFor = (
  mode: PermissionMode,
  configOptions: readonly ConfigOptionDto[]
): string | undefined => {
  const modeOption = configOptions.find((option) => option.id === "mode");
  if (modeOption === undefined) {
    return undefined;
  }
  const candidates = ACP_MODE_CANDIDATES[mode];
  return modeOption.options.find((choice) => candidates.includes(choice.value))
    ?.value;
};

/** True while the workspace is mid-turn (Stop button, queue-on-Enter). */
const isActiveTurnStatus = (status: WorkspaceStatus | undefined): boolean =>
  status === "streaming" || status === "needs_approval";

let activeWsClient: WsClient | null = null;
let activeBaseUrl = "";
let activeToken = "";
let unsubscribeWs: (() => void) | null = null;

const scopeKey = createMemo(() => activeContextKey());

const thread = createMemo(() => threadsByScope()[scopeKey()] ?? EXAMPLE_THREAD);

const queuedPrompts = createMemo(
  () => queuedMessagesByWorkspace()[scopeKey()] ?? []
);

/** Live composer config for the active workspace (undefined until a session). */
const workspaceConfig = createMemo(
  () => workspaceConfigByWorkspace()[scopeKey()]
);

/** Latest coalesced context usage for the active workspace. */
const workspaceUsage = createMemo(
  () => workspaceUsageByWorkspace()[scopeKey()]
);

/** Harness the active workspace runs on (`vibe-acp` | `antigravity`). */
const workspaceHarnessId = createMemo(
  () => workspaceConfigByWorkspace()[scopeKey()]?.harnessId ?? "vibe-acp"
);

/**
 * True when `chat.steer` runs a concurrent prompt (**Steer**) instead of
 * cancelling the live turn (**Interrupt & send**).
 */
const promptSteers = createMemo(
  () => workspaceConfigByWorkspace()[scopeKey()]?.promptSteers === true
);

/** True while the workspace ignores the active Profile's role config. */
const overridesProfile = createMemo(
  () => workspaceConfigByWorkspace()[scopeKey()]?.overridesProfile === true
);

/** Reloads the harness catalog from the server (best-effort). */
const refreshHarnesses = async (): Promise<void> => {
  const catalog = await fetchHarnesses();
  if (catalog !== null) {
    flush(() => {
      setHarnesses(catalog);
    });
  }
};

/** Switches the active workspace's harness (server tears down its subprocess). */
const setWorkspaceHarness = (harnessId: string): void => {
  const workspaceId = scopeKey();
  chatLogger.info("workspace_set_harness", { harnessId, workspaceId });
  flush(() => {
    setSignInRequired(false);
  });
  activeWsClient?.send({
    type: "workspace.setHarness",
    harnessId,
    workspaceId,
  });
};

/**
 * Drops the workspace's manual Harness/Model/Thinking overrides and re-applies
 * the active Profile's config for its current role.
 */
const resetToProfile = (): void => {
  const workspaceId = scopeKey();
  chatLogger.info("workspace_reset_to_profile", { workspaceId });
  activeWsClient?.send({ type: "workspace.resetToProfile", workspaceId });
};

/** Dismisses the `agy --login` banner after the user signs in. */
const dismissSignIn = (): void => {
  flush(() => {
    setSignInRequired(false);
  });
};

const handleWorkspaceConfig = (
  event: Extract<ServerEvent, { type: "workspace.config" }>
): void => {
  flush(() => {
    setWorkspaceConfigByWorkspace((prev) => ({
      ...prev,
      [event.workspaceId]: {
        configOptions: [...event.configOptions],
        harnessId: event.harnessId,
        overridesProfile: event.overridesProfile,
        promptSteers: event.promptSteers,
        selected: event.selected,
      },
    }));
    // A successful config replay means the harness session opened: the
    // sign-in hint no longer applies.
    setSignInRequired(false);
  });
};

const handleWorkspaceUsage = (
  event: Extract<ServerEvent, { type: "workspace.usage" }>
): void => {
  flush(() => {
    setWorkspaceUsageByWorkspace((prev) => ({
      ...prev,
      [event.workspaceId]: { used: event.used, size: event.size },
    }));
  });
};

/** Composer selection change: Model / Thinking / Permission mode. */
const setWorkspaceConfig = (configId: string, value: string): void => {
  const workspaceId = scopeKey();
  chatLogger.info("workspace_set_config", { configId, value, workspaceId });
  activeWsClient?.send({
    type: "workspace.setConfig",
    workspaceId,
    configId,
    value,
  });
};

const getDraft = (workspaceId: string): string => {
  if (typeof localStorage === "undefined") {
    return "";
  }
  return localStorage.getItem(`${DRAFT_KEY_PREFIX}${workspaceId}`) ?? "";
};

const setDraft = (workspaceId: string, text: string): void => {
  if (typeof localStorage === "undefined") {
    return;
  }
  const key = `${DRAFT_KEY_PREFIX}${workspaceId}`;
  if (text.length === 0) {
    localStorage.removeItem(key);
  } else {
    localStorage.setItem(key, text);
  }
};

const applyTurnAckToStore = (
  sessionStore: SessionStore,
  event: Extract<ServerEvent, { type: "turn.ack" }>
): void => {
  const { turns } = sessionStore.store;
  let pendingIdx = -1;
  for (let i = turns.length - 1; i >= 0; i--) {
    if (turns[i]?.turnId === null) {
      pendingIdx = i;
      break;
    }
  }
  if (pendingIdx < 0) {
    // Server-initiated turn (auto-drain, steer, workspace.resume): no
    // optimistic turn was pre-created, so open one from the ack payload.
    const userText = event.userText ?? "";
    sessionStore.actions.startTurn(
      {
        content: userText,
        id: event.userBlockId,
        isStreaming: false,
        parts: [{ type: "text", text: userText }],
        role: "user",
        timestamp: event.timestamp ?? Date.now(),
      },
      event.timestamp
    );
    const createdIdx = sessionStore.store.turns.length - 1;
    sessionStore.setStore((s) => {
      const t = s.turns[createdIdx];
      if (!t) {
        return;
      }
      t.turnId = event.turnId;
      if (event.timestamp !== undefined) {
        t.startedAt = event.timestamp;
      }
    });
    return;
  }
  sessionStore.setStore((s) => {
    const t = s.turns[pendingIdx];
    if (!t) {
      return;
    }
    t.turnId = event.turnId;
    if (event.timestamp !== undefined) {
      t.startedAt = event.timestamp;
    }
    if (t.userMessage) {
      t.userMessage.id = event.userBlockId;
      if (event.timestamp !== undefined) {
        t.userMessage.timestamp = event.timestamp;
      }
    }
  });
};

const handleTurnAck = (
  event: Extract<ServerEvent, { type: "turn.ack" }>,
  isActiveScope: boolean
): void => {
  flush(() => {
    setWorkspaceStatus((prev) => ({
      ...prev,
      [event.workspaceId]: "streaming",
    }));
    if (!isActiveScope) {
      return;
    }
    applyTurnAckToStore(activeSessionStore, event);
    chatLogger.info("turn_ack", {
      turnId: event.turnId,
      workspaceId: event.workspaceId,
    });
  });
};

const hasNonEmptyTextPart = (msg: UIMessage | null | undefined): boolean =>
  Boolean(
    msg?.parts.some((p) => p.type === "text" && p.text.trim().length > 0)
  );

/**
 * Notice-only messages (e.g. a `/compact` divider) stay in the summary slot:
 * moving them into intermediates would hide the divider behind the collapse
 * toggle, and they carry no answer text to keep.
 */
const isNoticeOnlyMessage = (msg: UIMessage | null | undefined): boolean =>
  Boolean(msg?.parts.some((p) => p.type === "notice")) &&
  !hasNonEmptyTextPart(msg);

const applyTurnEndToStore = (
  sessionStore: SessionStore,
  event: Extract<ServerEvent, { type: "turn.end" }>
): void => {
  const currentMsgId = sessionStore.actions.getCurrentMessageId();
  if (currentMsgId) {
    sessionStore.actions.finalizeMessage(currentMsgId);
  }
  const endedAt = event.timestamp ?? Date.now();
  sessionStore.actions.finalizeTurn(endedAt);
  const lastIdx = sessionStore.store.turns.length - 1;
  if (lastIdx >= 0) {
    sessionStore.setStore((s) => {
      const t = s.turns[lastIdx];
      if (!t) {
        return;
      }
      // Keep only a final text summary outside the collapsible section;
      // trailing thoughts/tools with no final answer belong in intermediates.
      // Notice-only messages are exempt so their divider stays visible.
      if (
        t.summary &&
        !hasNonEmptyTextPart(t.summary) &&
        !isNoticeOnlyMessage(t.summary)
      ) {
        t.intermediates.push(t.summary);
        t.summary = null;
      }
      t.intermediateCount = t.intermediates.length;
      if (t.summary) {
        t.summary.timestamp = endedAt;
      }
      if (event.status === "interrupted" || event.status === "cancelled") {
        t.interrupted = true;
      }
      if (event.status === "error" && !t.error) {
        t.error = "Turn failed";
      }
    });
  }
  sessionStore.actions.clearCurrentMessage();
};

const handleTurnEnd = (
  event: Extract<ServerEvent, { type: "turn.end" }>,
  isActiveScope: boolean
): void => {
  flush(() => {
    setWorkspaceStatus((prev) => ({ ...prev, [event.workspaceId]: "idle" }));
    setWorkspaceHarnessPhase((prev) => {
      if (prev[event.workspaceId] === undefined) {
        return prev;
      }
      const next = { ...prev };
      delete next[event.workspaceId];
      return next;
    });
    // The server settles every pending permission for the workspace on turn
    // end (cancelled outcome), so drop any still-visible permission cards.
    for (const perm of permissionQueue()) {
      if (perm.workspaceId === event.workspaceId) {
        removePermission(perm.id);
      }
    }
    if (!isActiveScope) {
      return;
    }
    applyTurnEndToStore(activeSessionStore, event);
    chatLogger.info("turn_end", {
      endedAt: event.timestamp ?? Date.now(),
      status: event.status,
      turnId: event.turnId,
      workspaceId: event.workspaceId,
    });
  });
};

const SIGN_IN_HINT_PATTERN =
  /agy --login|not signed in|authentication required/iu;

const handleServerError = (
  event: Extract<ServerEvent, { type: "server.error" }>
): void => {
  chatLogger.error("server_error", event.message, {
    workspaceId: event.workspaceId,
  });
  if (SIGN_IN_HINT_PATTERN.test(event.message)) {
    // `agy` needs host credentials: show the actionable banner instead of a
    // raw `-32000` turn failure.
    flush(() => {
      setSignInRequired(true);
    });
  }
  if (event.workspaceId !== scopeKey()) {
    return;
  }
  const lastIdx = activeSessionStore.store.turns.length - 1;
  if (lastIdx < 0) {
    return;
  }
  flush(() => {
    activeSessionStore.setStore((s) => {
      const t = s.turns[lastIdx];
      if (t && t.endedAt === null) {
        t.error = event.message;
      }
    });
  });
};

type ToolCallPayload = Extract<
  Extract<ServerEvent, { type: "acp.update" }>["payload"],
  { kind: "tool_call" }
>;

const toToolPartFields = (payload: ToolCallPayload) => {
  const toolName = payload.toolName ?? payload.toolKind;
  const input =
    payload.rawInput === undefined
      ? payload.title
        ? { title: payload.title }
        : {}
      : payload.rawInput;
  const details = {
    acpKind: payload.toolKind,
    ...(payload.exitCode === undefined ? {} : { exitCode: payload.exitCode }),
    ...(payload.locations === undefined
      ? {}
      : { locations: payload.locations }),
    ...(payload.title ? { title: payload.title } : {}),
  };
  return {
    details,
    input,
    output: payload.output,
    toolName,
  };
};

const findTurnMessageById = (
  msgId: string,
  sessionStore: SessionStore = activeSessionStore
): UIMessage | undefined => {
  const turn = sessionStore.store.turns.at(-1);
  if (!turn) {
    return undefined;
  }
  if (turn.summary?.id === msgId) {
    return turn.summary;
  }
  return turn.intermediates.find((m) => m.id === msgId);
};

const findToolCallOwnerMessage = (
  toolCallId: string,
  sessionStore: SessionStore = activeSessionStore
): UIMessage | undefined => {
  const turn = sessionStore.store.turns.at(-1);
  if (!turn) {
    return undefined;
  }
  const hasTool = (m: UIMessage): boolean =>
    m.parts.some((p) => p.type === "tool_call" && p.toolCallId === toolCallId);
  if (turn.summary && hasTool(turn.summary)) {
    return turn.summary;
  }
  return turn.intermediates.find(hasTool);
};

const currentSummaryHasText = (
  sessionStore: SessionStore = activeSessionStore
): boolean =>
  Boolean(
    sessionStore.store.turns
      .at(-1)
      ?.summary?.parts.some((p) => p.type === "text")
  );

const ensureAssistantMessage = (
  blockId: string,
  isStreaming: boolean,
  splitOnNewBlock = false,
  sessionStore: SessionStore = activeSessionStore
): string => {
  if (findTurnMessageById(blockId, sessionStore)) {
    return blockId;
  }
  const currentMsgId = sessionStore.actions.getCurrentMessageId();
  if (currentMsgId && (!splitOnNewBlock || currentMsgId === blockId)) {
    return currentMsgId;
  }
  if (currentMsgId && splitOnNewBlock) {
    sessionStore.actions.finalizeMessage(currentMsgId);
  }
  sessionStore.actions.addAssistantMessage({
    content: "",
    id: blockId,
    isStreaming,
    parts: [],
    role: "assistant",
    timestamp: Date.now(),
  });
  return blockId;
};

const updateLiveToolCall = (
  msgId: string,
  payload: ToolCallPayload,
  sessionStore: SessionStore = activeSessionStore
): void => {
  const fields = toToolPartFields(payload);
  const turn = sessionStore.store.turns.at(-1);
  const existingMsg =
    turn?.summary?.id === msgId
      ? turn.summary
      : turn?.intermediates.find((m) => m.id === msgId);
  const existingPart = existingMsg?.parts.find(
    (p) => p.type === "tool_call" && p.toolCallId === payload.toolCallId
  );

  if (!existingPart) {
    sessionStore.actions.addToolCall(
      msgId,
      payload.toolCallId,
      fields.toolName,
      fields.input
    );
  }
  sessionStore.setStore((s) => {
    const t = s.turns.at(-1);
    const msg =
      t?.summary?.id === msgId
        ? t.summary
        : t?.intermediates.find((m) => m.id === msgId);
    const part = msg?.parts.find(
      (p) => p.type === "tool_call" && p.toolCallId === payload.toolCallId
    );
    if (part && part.type === "tool_call") {
      part.toolName = fields.toolName;
      part.input = fields.input;
      part.details = fields.details;
    }
  });
  flush();

  if (payload.status !== "pending") {
    sessionStore.actions.completeToolCall(
      msgId,
      payload.toolCallId,
      fields.output ?? "",
      payload.status === "error",
      fields.details
    );
  }
};

const applyAcpContentUpdateToStore = (
  sessionStore: SessionStore,
  event: Extract<ServerEvent, { type: "acp.update" }>
): boolean => {
  const { payload, blockId, settled } = event;
  if (payload.kind === "notice") {
    // Durable divider (`Switched from X to Y` or `/compact` result).
    const notice = {
      tone: payload.tone,
      label: payload.label,
      ...(payload.detail === undefined ? {} : { detail: payload.detail }),
      ...(payload.gate === undefined ? {} : { gate: payload.gate }),
    };
    if (event.beforeTurnId === undefined) {
      const existingTurn = sessionStore.store.turns.some(
        (turn) => turn.turnId === event.turnId || turn.id === event.turnId
      );
      if (existingTurn) {
        sessionStore.actions.addNotice(notice);
      } else {
        sessionStore.actions.addNoticeTurn(notice, event.turnId);
      }
    } else {
      sessionStore.actions.addNoticeBeforeTurn(
        event.beforeTurnId,
        notice,
        event.turnId
      );
    }
    return true;
  }
  if (payload.kind === "text") {
    ensureAssistantMessage(blockId, !settled, true, sessionStore);
    if (payload.text.length > 0) {
      sessionStore.actions.appendTextToken(blockId, payload.text);
    }
    if (settled) {
      sessionStore.actions.finalizeMessage(blockId);
    }
    return true;
  }
  if (payload.kind === "thinking") {
    const msgId = ensureAssistantMessage(
      blockId,
      !settled,
      currentSummaryHasText(sessionStore),
      sessionStore
    );
    if (payload.text.length > 0) {
      sessionStore.actions.appendThinkingToken(msgId, payload.text);
    }
    if (settled) {
      // A settled thinking block (broadcast when the server closes it) must
      // end the thought mid-turn: until then ThinkingStep keeps its streaming
      // caret blinking on text that is already complete.
      sessionStore.actions.finalizeMessage(msgId);
    }
    return true;
  }
  if (payload.kind === "tool_call") {
    const existingOwner = findToolCallOwnerMessage(
      payload.toolCallId,
      sessionStore
    );
    const msgId =
      existingOwner?.id ??
      ensureAssistantMessage(
        blockId,
        true,
        currentSummaryHasText(sessionStore),
        sessionStore
      );
    updateLiveToolCall(msgId, payload, sessionStore);
    return true;
  }
  return false;
};

const handleAcpUpdate = (
  event: Extract<ServerEvent, { type: "acp.update" }>
): void => {
  if (event.payload.kind === "tool_call") {
    chatLogger.info("acp_tool_call", {
      status: event.payload.status,
      title: event.payload.title,
      toolCallId: event.payload.toolCallId,
      toolKind: event.payload.toolKind,
    });
  }
  if (applyAcpContentUpdateToStore(activeSessionStore, event)) {
    return;
  }
  const { payload, blockId } = event;
  if (payload.kind === "permission") {
    const approveAlwaysOpt = payload.options.find(
      (o) => o.optionId === "allow_always" || o.optionId.includes("always")
    )?.optionId;
    const approveOpt =
      payload.options.find((o) => o.optionId === "allow_once")?.optionId ??
      payload.options[0]?.optionId ??
      "allow";
    const denyOpt =
      payload.options.find(
        (o) => o.optionId.includes("reject") || o.optionId.includes("deny")
      )?.optionId ?? "deny";

    const mode = permissionMode();
    const activeTurn = activeSessionStore.store.turns.at(-1);
    const matchingTool = [
      ...(activeTurn?.intermediates ?? []),
      ...(activeTurn?.summary ? [activeTurn.summary] : []),
    ]
      .flatMap((m) => m.parts)
      .find(
        (p) => p.type === "tool_call" && p.toolCallId === payload.toolCallId
      );
    const toolDetails =
      matchingTool &&
      matchingTool.type === "tool_call" &&
      typeof matchingTool.details === "object" &&
      matchingTool.details !== null
        ? (matchingTool.details as { acpKind?: string; kind?: string })
        : undefined;
    const category =
      matchingTool && matchingTool.type === "tool_call"
        ? classifyToolCategory(
            matchingTool.toolName,
            toolDetails?.acpKind,
            toolDetails?.kind
          )
        : "other";
    const isEditOrReadCategory =
      category === "read" ||
      category === "search" ||
      category === "listFiles" ||
      category === "fileChange";

    // Question cards (`elicitation` / `interaction_`) always wait for the
    // user, even in full access: they carry the agent's own questions.
    if (payload.question !== undefined) {
      chatLogger.info("acp_permission_question", {
        permissionId: blockId,
        title: payload.title,
        workspaceId: event.workspaceId,
      });
      enqueuePermission({
        approveOptionId: approveOpt,
        denyOptionId: denyOpt,
        id: blockId,
        missionName: event.workspaceId,
        question: payload.question,
        title: payload.title,
        toolCallId: payload.toolCallId,
        workspaceId: event.workspaceId,
        ...(payload.warning === undefined ? {} : { warning: payload.warning }),
      });
      flush(() => {
        setWorkspaceStatus((prev) => ({
          ...prev,
          [event.workspaceId]: "needs_approval",
        }));
      });
      return;
    }

    if (
      mode === "full_access" ||
      (mode === "accept_edits" && isEditOrReadCategory)
    ) {
      const chosenOption = approveAlwaysOpt ?? approveOpt;
      chatLogger.info("acp_permission_auto_approved", {
        category,
        mode,
        optionId: chosenOption,
        permissionId: blockId,
        title: payload.title,
        workspaceId: event.workspaceId,
      });
      activeWsClient?.send({
        optionId: chosenOption,
        permissionId: blockId,
        type: "permission.reply",
      });
      return;
    }

    chatLogger.info("acp_permission", {
      permissionId: blockId,
      title: payload.title,
      toolCallId: payload.toolCallId,
      workspaceId: event.workspaceId,
    });
    flush(() => {
      setWorkspaceStatus((prev) => ({
        ...prev,
        [event.workspaceId]: "needs_approval",
      }));
    });
    enqueuePermission({
      approveAlwaysOptionId: approveAlwaysOpt,
      approveOptionId: approveOpt,
      denyOptionId: denyOpt,
      id: blockId,
      missionName: event.workspaceId,
      title: payload.title,
      toolCallId: payload.toolCallId,
      workspaceId: event.workspaceId,
      ...(payload.warning === undefined ? {} : { warning: payload.warning }),
    });
  }
};

const handleQueueUpdated = (
  event: Extract<ServerEvent, { type: "queue.updated" }>
): void => {
  flush(() => {
    setQueuedMessagesByWorkspace((prev) => ({
      ...prev,
      [event.workspaceId]: [...event.messages],
    }));
  });
};

const handleInterruptedSummary = (
  event: Extract<ServerEvent, { type: "interrupted.summary" }>
): void => {
  flush(() => {
    setWorkspaceStatus((prev) => {
      const next = { ...prev };
      const interruptedIds = new Set(
        event.workspaces.map((w) => w.workspaceId)
      );
      for (const id of Object.keys(next)) {
        if (next[id] === "interrupted" && !interruptedIds.has(id)) {
          next[id] = "idle";
        }
      }
      for (const workspace of event.workspaces) {
        next[workspace.workspaceId] = "interrupted";
      }
      return next;
    });
  });
  setInterrupted(
    event.workspaces.map((w) => ({
      turnId: w.turnId,
      workspaceId: w.workspaceId,
    }))
  );
};

const handleServerEvent = (event: ServerEvent): void => {
  if (event.type === "server.error") {
    handleServerError(event);
    return;
  }

  if (event.type === "server.ready") {
    return;
  }

  if (event.type === "queue.updated") {
    handleQueueUpdated(event);
    return;
  }

  if (event.type === "interrupted.summary") {
    handleInterruptedSummary(event);
    return;
  }

  if (event.type === "workspace.config") {
    handleWorkspaceConfig(event);
    return;
  }

  if (event.type === "explore.update") {
    handleExploreUpdate(event);
    return;
  }

  if (event.type === "workspace.harnessPhase") {
    flush(() => {
      setWorkspaceHarnessPhase((prev) => {
        if (event.phase === null) {
          if (prev[event.workspaceId] === undefined) {
            return prev;
          }
          const next = { ...prev };
          delete next[event.workspaceId];
          return next;
        }
        return {
          ...prev,
          [event.workspaceId]: {
            harnessId: event.harnessId,
            phase: event.phase,
          },
        };
      });
    });
    return;
  }

  if (event.type === "workspace.usage") {
    handleWorkspaceUsage(event);
    return;
  }

  if (event.type === "harness.install.updated") {
    // Providers settings cards patch `installState` live from these events;
    // listeners refresh `/harnesses` themselves once a terminal state lands.
    for (const listener of harnessInstallListeners()) {
      listener(event);
    }
    return;
  }

  const isActiveScope = event.workspaceId === scopeKey();

  if (event.type === "turn.ack") {
    handleTurnAck(event, isActiveScope);
    return;
  }

  if (event.type === "turn.end") {
    handleTurnEnd(event, isActiveScope);
    return;
  }

  if (event.type === "acp.update" && isActiveScope) {
    if (event.payload.kind !== "notice") {
      setWorkspaceHarnessPhase((prev) => {
        if (prev[event.workspaceId] === undefined) {
          return prev;
        }
        const next = { ...prev };
        delete next[event.workspaceId];
        return next;
      });
    }
    handleAcpUpdate(event);
  }
};

const connectChatRuntime = (
  client: WsClient,
  baseUrl: string,
  token: string
): void => {
  unsubscribeWs?.();
  activeWsClient = client;
  activeBaseUrl = baseUrl.replace(/\/$/, "");
  activeToken = token;
  unsubscribeWs = client.onEvent(handleServerEvent);
  // Harness catalog drives the composer chip; refresh is best-effort.
  void refreshHarnesses();
};

const TOOL_STATUS_MAP = {
  completed: "done",
  error: "error",
  pending: "running",
} as const;

const toThinkingPart = (
  b: TurnSummaryDto["blocks"][number],
  blockCreatedAt: number | null,
  blockUpdatedAt: number | null
) => ({
  endedAt:
    b.status === "settled"
      ? (blockUpdatedAt ?? blockCreatedAt ?? undefined)
      : undefined,
  startedAt: blockCreatedAt ?? undefined,
  text: b.payload.kind === "thinking" ? b.payload.text : "",
  type: "thinking" as const,
});

const summarizeAssistantBlocks = (
  assistantBlocks: TurnSummaryDto["blocks"]
) => {
  const intermediateParts: Turn["intermediates"][number]["parts"] = [];
  const noticeParts: MessagePart[] = [];
  const textChunks: string[] = [];
  let lastBlockCreatedAt: number | null = null;
  let lastTextTimestamp: number | null = null;

  let lastNonTextIndex = -1;
  for (let i = 0; i < assistantBlocks.length; i += 1) {
    const kind = assistantBlocks[i]?.payload.kind;
    if (kind === "thinking" || kind === "tool_call") {
      lastNonTextIndex = i;
    }
  }

  for (let i = 0; i < assistantBlocks.length; i += 1) {
    const b = assistantBlocks[i]!;
    const blockCreatedAt = parseServerTimestamp(b.createdAt);
    const blockUpdatedAt = parseServerTimestamp(b.updatedAt);
    if (blockCreatedAt !== null) {
      lastBlockCreatedAt = Math.max(
        lastBlockCreatedAt ?? blockCreatedAt,
        blockCreatedAt
      );
    }
    if (b.payload.kind === "thinking") {
      intermediateParts.push(toThinkingPart(b, blockCreatedAt, blockUpdatedAt));
    } else if (b.payload.kind === "tool_call") {
      const fields = toToolPartFields(b.payload);
      intermediateParts.push({
        details: fields.details,
        input: fields.input,
        ...(fields.output === undefined ? {} : { result: fields.output }),
        status: TOOL_STATUS_MAP[b.payload.status],
        toolCallId: b.payload.toolCallId,
        toolName: fields.toolName,
        type: "tool_call",
      });
    } else if (b.payload.kind === "notice") {
      // Durable divider (e.g. `/compact`): rendered as its own centered line,
      // kept out of the collapse toggle so a reload matches the live view.
      noticeParts.push({
        type: "notice",
        tone: b.payload.tone,
        label: b.payload.label,
        ...(b.payload.detail === undefined ? {} : { detail: b.payload.detail }),
        ...(b.payload.gate === undefined ? {} : { gate: b.payload.gate }),
      });
    } else if (b.kind === "text" && b.payload.kind === "text") {
      if (i <= lastNonTextIndex) {
        if (b.payload.text.trim().length > 0) {
          intermediateParts.push({ type: "text", text: b.payload.text });
        }
      } else {
        textChunks.push(b.payload.text);
        lastTextTimestamp =
          blockUpdatedAt ?? blockCreatedAt ?? lastTextTimestamp;
      }
    }
  }

  return {
    intermediateParts,
    lastBlockCreatedAt,
    lastTextTimestamp,
    noticeParts,
    textContent: textChunks.join(""),
  };
};

const turnSummaryDtoToTurn = (dto: TurnSummaryDto): Turn => {
  // The first block persisted by createTurn is the user prompt block itself;
  // exclude it from the assistant summary so the user text isn't echoed twice.
  const firstBlock = dto.blocks[0];
  const isEchoedUserPrompt =
    firstBlock?.kind === "text" &&
    firstBlock.payload.kind === "text" &&
    firstBlock.payload.text === dto.userText;
  const assistantBlocks = isEchoedUserPrompt ? dto.blocks.slice(1) : dto.blocks;

  const startedAt = parseServerTimestamp(dto.createdAt) ?? Date.now();
  const {
    intermediateParts,
    lastBlockCreatedAt,
    lastTextTimestamp,
    noticeParts,
    textContent,
  } = summarizeAssistantBlocks(assistantBlocks);

  const fallbackEndedAt =
    lastBlockCreatedAt === null
      ? startedAt
      : Math.max(startedAt, lastBlockCreatedAt);
  const endedAt =
    dto.status === "streaming"
      ? null
      : (parseServerTimestamp(dto.completedAt) ?? fallbackEndedAt);
  const summaryTimestamp = endedAt ?? lastTextTimestamp ?? startedAt;

  const intermediates: UIMessage[] =
    intermediateParts.length > 0
      ? [
          {
            content: "",
            id: `${dto.id}-intermediates`,
            isStreaming: false,
            parts: intermediateParts,
            role: "assistant",
            timestamp: startedAt,
          },
        ]
      : [];

  // Notices ride the summary slot: after the answer when text exists, or as
  // the only content of a divider-only turn (matching the live view).
  const summaryParts: MessagePart[] = [
    ...(textContent.length > 0
      ? [{ type: "text" as const, text: textContent }]
      : []),
    ...noticeParts,
  ];

  const summary: UIMessage | null =
    summaryParts.length > 0
      ? {
          content: textContent,
          id: `${dto.id}-summary`,
          isStreaming: dto.status === "streaming",
          parts: summaryParts,
          role: "assistant",
          timestamp: summaryTimestamp,
        }
      : null;

  // A divider turn (`Switched harness to ...`) has no echoed prompt block, so
  // it renders as its notice line only instead of a stray user bubble.
  const hasPrompt = firstBlock?.payload.kind === "text" && dto.userText !== "";
  return {
    endedAt,
    error: dto.status === "error" ? "Turn failed" : null,
    id: dto.id,
    interrupted: dto.status === "interrupted",
    intermediateCount: intermediates.length,
    intermediates,
    intermediatesLoaded: true,
    loadedMessageIds: [],
    startedAt,
    summary,
    turnId: dto.id,
    userMessage: hasPrompt
      ? {
          content: dto.userText,
          id: `${dto.id}-user`,
          isStreaming: false,
          parts: [{ type: "text", text: dto.userText }],
          role: "user",
          timestamp: startedAt,
        }
      : null,
    working: dto.status === "streaming",
  };
};

const fetchTurnsPage = async (
  workspaceId: string,
  beforeSeq?: number
): Promise<{ turns: Turn[]; nextBeforeSeq: number | null }> => {
  if (!activeBaseUrl || typeof fetch === "undefined") {
    return { turns: [], nextBeforeSeq: null };
  }
  const url = new URL(
    `${activeBaseUrl}/workspaces/${encodeURIComponent(workspaceId)}/turns`
  );
  url.searchParams.set("limit", String(DEFAULT_PAGE_LIMIT));
  if (activeToken) {
    url.searchParams.set("token", activeToken);
  }
  if (beforeSeq !== undefined) {
    url.searchParams.set("beforeSeq", String(beforeSeq));
  }
  try {
    const res = await fetch(url.toString());
    if (!res.ok) {
      chatLogger.warn("fetch_turns_failed", {
        status: res.status,
        workspaceId,
      });
      return { turns: [], nextBeforeSeq: null };
    }
    const data = (await res.json()) as {
      turns?: (TurnSummaryDto | Turn)[];
      nextBeforeSeq?: number | null;
    };
    const mapped = (data.turns ?? []).map((t) =>
      "userText" in t ? turnSummaryDtoToTurn(t) : t
    );
    chatLogger.info("fetch_turns", {
      count: mapped.length,
      status: res.status,
      workspaceId,
    });
    return {
      turns: mapped,
      nextBeforeSeq: data.nextBeforeSeq ?? null,
    };
  } catch (error) {
    chatLogger.error("fetch_turns_error", error, { workspaceId });
    return { turns: [], nextBeforeSeq: null };
  }
};

const switchWorkspace = async (workspaceId: string): Promise<void> => {
  // Evict previous workspace's turns from renderer RAM immediately.
  activeSessionStore.actions.reset();
  flush(() => {
    setOldestSeq(null);
    setHasMoreTurns(false);
  });

  activeWsClient?.subscribe(workspaceId);
  if (permissionMode() !== "ask") {
    syncPermissionModeToServer(workspaceId, permissionMode());
  }

  const page = await fetchTurnsPage(workspaceId);
  if (page.turns.length > 0) {
    activeSessionStore.actions.loadTurns(page.turns);
  }
  flush(() => {
    setOldestSeq(page.nextBeforeSeq);
    setHasMoreTurns(page.nextBeforeSeq !== null);
  });
};

const loadOlderTurns = async (workspaceId: string): Promise<void> => {
  const cursor = oldestSeq();
  if (cursor === null) {
    return;
  }
  const page = await fetchTurnsPage(workspaceId, cursor);
  if (page.turns.length > 0) {
    const merged = [...page.turns, ...activeSessionStore.store.turns];
    activeSessionStore.actions.loadTurns(merged);
  }
  flush(() => {
    setOldestSeq(page.nextBeforeSeq);
    setHasMoreTurns(page.nextBeforeSeq !== null);
  });
};

const sendMessage = (content: string): void => {
  const trimmed = content.trim();
  if (trimmed.length === 0) {
    return;
  }
  const key = scopeKey();
  if (isActiveTurnStatus(workspaceStatus()[key])) {
    // Mid-turn: hand the message to the server-owned follow-up queue instead
    // of sending; the server drains it after the turn completes.
    chatLogger.info("queue_message", { workspaceId: key });
    activeWsClient?.send({
      text: trimmed,
      type: "chat.queue",
      workspaceId: key,
    });
    return;
  }
  flush(() => {
    const message: ChatMessage = {
      id: `msg-${nextMessageNumber()}`,
      role: "user",
      content: trimmed,
    };
    setNextMessageNumber(nextMessageNumber() + 1);
    setThreadsByScope((prev) => {
      const current = prev[key] ?? EXAMPLE_THREAD;
      return { ...prev, [key]: [...current, message] };
    });

    activeSessionStore.actions.startTurn({
      content: trimmed,
      id: message.id,
      isStreaming: false,
      parts: [{ type: "text", text: trimmed }],
      role: "user",
      timestamp: Date.now(),
    });
  });

  chatLogger.info("send_message", {
    turnsCount: activeSessionStore.store.turns.length,
    workspaceId: key,
  });

  activeWsClient?.send({
    type: "chat.send",
    workspaceId: key,
    text: trimmed,
  });
};

const resetChat = (): void => {
  flush(() => {
    setThreadsByScope({});
    setNextMessageNumber(1);
    setWorkspaceStatus({});
    setWorkspaceHarnessPhase({});
    setExploreStreams({});
    setOldestSeq(null);
    setHasMoreTurns(false);
    setQueuedMessagesByWorkspace({});
    setWorkspaceConfigByWorkspace({});
    setWorkspaceUsageByWorkspace({});
    setSignInRequired(false);
  });
  activeSessionStore.actions.reset();
};

const cancelTurn = (): void => {
  const key = scopeKey();
  chatLogger.info("cancel_turn", { workspaceId: key });
  activeWsClient?.send({ type: "chat.cancel", workspaceId: key });
};

const steerQueuedMessage = (messageId?: string): void => {
  const key = scopeKey();
  chatLogger.info("steer_message", { messageId, workspaceId: key });
  activeWsClient?.send({
    ...(messageId === undefined ? {} : { messageId }),
    type: "chat.steer",
    workspaceId: key,
  });
};

const removeQueuedMessage = (messageId: string): void => {
  chatLogger.info("queue_delete", { messageId });
  activeWsClient?.send({ messageId, type: "chat.queueDelete" });
};

const resumeInterruptedWorkspaces = (): void => {
  chatLogger.info("resume_all", {});
  activeWsClient?.send({ type: "workspace.resume" });
};

/** Revives a Mission's wedged orchestration run (resets failed tasks). */
const resumeMission = (workspaceId: string): void => {
  chatLogger.info("resume_mission", { workspaceId });
  activeWsClient?.send({
    type: "workspace.resume",
    workspaceIds: [workspaceId],
  });
};

const lastUserMessageForWorkspace = (
  workspaceId: string
): string | undefined => {
  const key = `${workspaceId}`;
  const messages = threadsByScope()[key] ?? EXAMPLE_THREAD;
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    if (messages[i]?.role === "user") {
      return messages[i]?.content;
    }
  }
  return undefined;
};

const replyPermission = (
  permission: QueuedPermission,
  optionId: string,
  content?: Readonly<Record<string, string | readonly string[]>>
): void => {
  removePermission(permission.id);
  chatLogger.info("permission_reply", {
    optionId,
    permissionId: permission.id,
    workspaceId: permission.workspaceId,
  });
  flush(() => {
    setWorkspaceStatus((prev) => ({
      ...prev,
      [permission.workspaceId]: "streaming",
    }));
  });
  activeWsClient?.send({
    optionId,
    permissionId: permission.id,
    type: "permission.reply",
    ...(content === undefined ? {} : { content }),
  });
};

/**
 * Answers an inline `elicitation` / `interaction_` questionnaire. The answers
 * travel back to the harness as the `elicitation/create` result content.
 */
const answerQuestion = (
  permission: QueuedPermission,
  optionId: string,
  content: Readonly<Record<string, string | readonly string[]>>
): void => {
  replyPermission(permission, optionId, content);
};

/**
 * Non-clobbering session reader for `agent:<id>` inspection tabs: hydrates
 * turns for any workspace id and tracks live WS updates without touching
 * `activeSessionStore`.
 */
const createAgentSessionReader = (workspaceId: string) => {
  const sessionStore = createSessionStore();
  const [loading, setLoading] = createSignal(true);
  let disposed = false;

  const unsubscribe = activeWsClient?.onEvent((event) => {
    if (disposed || !("workspaceId" in event)) {
      return;
    }
    if (event.workspaceId !== workspaceId) {
      return;
    }
    if (event.type === "turn.ack") {
      flush(() => applyTurnAckToStore(sessionStore, event));
      return;
    }
    if (event.type === "turn.end") {
      flush(() => applyTurnEndToStore(sessionStore, event));
      return;
    }
    if (event.type === "acp.update") {
      flush(() => {
        applyAcpContentUpdateToStore(sessionStore, event);
      });
    }
  });

  const refresh = async (): Promise<void> => {
    setLoading(true);
    const page = await fetchTurnsPage(workspaceId);
    if (disposed) {
      return;
    }
    flush(() => {
      if (page.turns.length > 0) {
        sessionStore.actions.loadTurns(page.turns);
      }
      setLoading(false);
    });
  };

  void refresh();

  const dispose = (): void => {
    disposed = true;
    unsubscribe?.();
  };

  return {
    dispose,
    loading,
    refresh,
    turns: () => sessionStore.store.turns,
  };
};

export {
  activeSessionStore,
  answerQuestion,
  cancelTurn,
  connectChatRuntime,
  createAgentSessionReader,
  dismissSignIn,
  exploreStreamFor,
  getDraft,
  harnesses,
  hasMoreTurns,
  isActiveTurnStatus,
  lastUserMessageForWorkspace,
  loadOlderTurns,
  onHarnessInstallUpdated,
  overridesProfile,
  permissionMode,
  promptSteers,
  queuedPrompts,
  refreshHarnesses,
  removeQueuedMessage,
  replyPermission,
  resetChat,
  resetToProfile,
  resumeInterruptedWorkspaces,
  resumeMission,
  sendMessage,
  setDraft,
  setPermissionMode,
  setWorkspaceConfig,
  setWorkspaceHarness,
  signInRequired,
  steerQueuedMessage,
  switchWorkspace,
  thread,
  workspaceConfig,
  workspaceHarnessId,
  workspaceHarnessPhase,
  workspaceStatus,
  workspaceUsage,
};
