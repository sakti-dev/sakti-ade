import type {
  ServerEvent,
  TurnSummaryDto,
  WorkspaceStatus,
} from "@sakti-code/server";
import { createMemo, createSignal, flush } from "solid-js";

import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import { createLogger } from "~/shared/lib/logger";
import type { WsClient } from "~/shared/lib/ws-client";

const chatLogger = createLogger({ domain: "CHAT", module: "chat-store" });
import { classifyToolCategory } from "../components/tools/tool-line-model";
import type { Turn, UIMessage } from "../types";
import {
  enqueuePermission,
  type QueuedPermission,
  removePermission,
} from "./notification-queue-store";
import { createSessionStore } from "./session-store";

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
const [permissionMode, setPermissionModeSignal] = createSignal<PermissionMode>(
  (typeof localStorage !== "undefined" &&
    (localStorage.getItem(
      "sakti-code:permission-mode"
    ) as PermissionMode | null)) ||
    "ask"
);

const setPermissionMode = (mode: PermissionMode): void => {
  flush(() => {
    setPermissionModeSignal(mode);
  });
  if (typeof localStorage !== "undefined") {
    localStorage.setItem("sakti-code:permission-mode", mode);
  }
};
const [hasMoreTurns, setHasMoreTurns] = createSignal(false);
const [oldestSeq, setOldestSeq] = createSignal<number | null>(null);

let activeWsClient: WsClient | null = null;
let activeBaseUrl = "";
let activeToken = "";
let unsubscribeWs: (() => void) | null = null;

const scopeKey = createMemo(() => activeContextKey());

const thread = createMemo(() => threadsByScope()[scopeKey()] ?? EXAMPLE_THREAD);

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
    const turns = activeSessionStore.store.turns;
    const lastIdx = turns.length - 1;
    if (lastIdx < 0 || turns[lastIdx]?.turnId !== null) {
      return;
    }
    activeSessionStore.setStore((s) => {
      const t = s.turns[lastIdx];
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

const handleTurnEnd = (
  event: Extract<ServerEvent, { type: "turn.end" }>,
  isActiveScope: boolean
): void => {
  flush(() => {
    setWorkspaceStatus((prev) => ({ ...prev, [event.workspaceId]: "idle" }));
    if (!isActiveScope) {
      return;
    }
    const currentMsgId = activeSessionStore.actions.getCurrentMessageId();
    if (currentMsgId) {
      activeSessionStore.actions.finalizeMessage(currentMsgId);
    }
    const endedAt = event.timestamp ?? Date.now();
    activeSessionStore.actions.finalizeTurn(endedAt);
    const lastIdx = activeSessionStore.store.turns.length - 1;
    if (lastIdx >= 0) {
      activeSessionStore.setStore((s) => {
        const t = s.turns[lastIdx];
        if (!t) {
          return;
        }
        // Keep only a final text summary outside the collapsible section;
        // trailing thoughts/tools with no final answer belong in intermediates.
        if (t.summary && !hasNonEmptyTextPart(t.summary)) {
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
    activeSessionStore.actions.clearCurrentMessage();
    chatLogger.info("turn_end", {
      endedAt,
      status: event.status,
      turnId: event.turnId,
      workspaceId: event.workspaceId,
    });
  });
};

const handleServerError = (
  event: Extract<ServerEvent, { type: "server.error" }>
): void => {
  chatLogger.error("server_error", event.message, {
    workspaceId: event.workspaceId,
  });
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
    payload.rawInput !== undefined
      ? payload.rawInput
      : payload.title
        ? { title: payload.title }
        : {};
  const details = {
    acpKind: payload.toolKind,
    ...(payload.exitCode !== undefined ? { exitCode: payload.exitCode } : {}),
    ...(payload.locations !== undefined
      ? { locations: payload.locations }
      : {}),
    ...(payload.title ? { title: payload.title } : {}),
  };
  return {
    details,
    input,
    output: payload.output,
    toolName,
  };
};

const findTurnMessageById = (msgId: string): UIMessage | undefined => {
  const turn = activeSessionStore.store.turns.at(-1);
  if (!turn) {
    return undefined;
  }
  if (turn.summary?.id === msgId) {
    return turn.summary;
  }
  return turn.intermediates.find((m) => m.id === msgId);
};

const findToolCallOwnerMessage = (
  toolCallId: string
): UIMessage | undefined => {
  const turn = activeSessionStore.store.turns.at(-1);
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

const currentSummaryHasText = (): boolean =>
  Boolean(
    activeSessionStore.store.turns
      .at(-1)
      ?.summary?.parts.some((p) => p.type === "text")
  );

const ensureAssistantMessage = (
  blockId: string,
  isStreaming: boolean,
  splitOnNewBlock = false
): string => {
  if (findTurnMessageById(blockId)) {
    return blockId;
  }
  const currentMsgId = activeSessionStore.actions.getCurrentMessageId();
  if (currentMsgId && (!splitOnNewBlock || currentMsgId === blockId)) {
    return currentMsgId;
  }
  if (currentMsgId && splitOnNewBlock) {
    activeSessionStore.actions.finalizeMessage(currentMsgId);
  }
  activeSessionStore.actions.addAssistantMessage({
    content: "",
    id: blockId,
    isStreaming,
    parts: [],
    role: "assistant",
    timestamp: Date.now(),
  });
  return blockId;
};

const updateLiveToolCall = (msgId: string, payload: ToolCallPayload): void => {
  const fields = toToolPartFields(payload);
  const turn = activeSessionStore.store.turns.at(-1);
  const existingMsg =
    turn?.summary?.id === msgId
      ? turn.summary
      : turn?.intermediates.find((m) => m.id === msgId);
  const existingPart = existingMsg?.parts.find(
    (p) => p.type === "tool_call" && p.toolCallId === payload.toolCallId
  );

  if (!existingPart) {
    activeSessionStore.actions.addToolCall(
      msgId,
      payload.toolCallId,
      fields.toolName,
      fields.input
    );
  }
  activeSessionStore.setStore((s) => {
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
    activeSessionStore.actions.completeToolCall(
      msgId,
      payload.toolCallId,
      fields.output ?? "",
      payload.status === "error",
      fields.details
    );
  }
};

const handleAcpUpdate = (
  event: Extract<ServerEvent, { type: "acp.update" }>
): void => {
  const { payload, blockId, settled } = event;
  if (payload.kind === "text") {
    ensureAssistantMessage(blockId, !settled, true);
    activeSessionStore.actions.appendTextToken(blockId, payload.text);
    if (settled) {
      activeSessionStore.actions.finalizeMessage(blockId);
    }
    return;
  }
  if (payload.kind === "thinking") {
    const msgId = ensureAssistantMessage(
      blockId,
      !settled,
      currentSummaryHasText()
    );
    activeSessionStore.actions.appendThinkingToken(msgId, payload.text);
    return;
  }
  if (payload.kind === "tool_call") {
    chatLogger.info("acp_tool_call", {
      status: payload.status,
      title: payload.title,
      toolCallId: payload.toolCallId,
      toolKind: payload.toolKind,
    });
    const existingOwner = findToolCallOwnerMessage(payload.toolCallId);
    const msgId =
      existingOwner?.id ??
      ensureAssistantMessage(blockId, true, currentSummaryHasText());
    updateLiveToolCall(msgId, payload);
    return;
  }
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
    });
  }
};

const handleServerEvent = (event: ServerEvent): void => {
  if (event.type === "server.error") {
    handleServerError(event);
    return;
  }

  if (event.type === "server.ready") {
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
        ...(fields.output !== undefined ? { result: fields.output } : {}),
        status: TOOL_STATUS_MAP[b.payload.status],
        toolCallId: b.payload.toolCallId,
        toolName: fields.toolName,
        type: "tool_call",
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
    textContent,
  } = summarizeAssistantBlocks(assistantBlocks);

  const fallbackEndedAt =
    lastBlockCreatedAt !== null
      ? Math.max(startedAt, lastBlockCreatedAt)
      : startedAt;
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

  const summary: UIMessage | null =
    textContent.length > 0
      ? {
          content: textContent,
          id: `${dto.id}-summary`,
          isStreaming: dto.status === "streaming",
          parts: [{ type: "text", text: textContent }],
          role: "assistant",
          timestamp: summaryTimestamp,
        }
      : null;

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
    userMessage: {
      content: dto.userText,
      id: `${dto.id}-user`,
      isStreaming: false,
      parts: [{ type: "text", text: dto.userText }],
      role: "user",
      timestamp: startedAt,
    },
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
    setOldestSeq(null);
    setHasMoreTurns(false);
  });
  activeSessionStore.actions.reset();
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
  optionId: string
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
  });
};

export {
  activeSessionStore,
  connectChatRuntime,
  getDraft,
  hasMoreTurns,
  lastUserMessageForWorkspace,
  loadOlderTurns,
  permissionMode,
  replyPermission,
  resetChat,
  sendMessage,
  setDraft,
  setPermissionMode,
  switchWorkspace,
  thread,
  workspaceStatus,
};
