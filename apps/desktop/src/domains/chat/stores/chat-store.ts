import type { ServerEvent, TurnSummaryDto, WorkspaceStatus } from "@sakti-code/server";
import { createMemo, createSignal, flush } from "solid-js";
import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import { createLogger } from "~/shared/lib/logger";
import type { WsClient } from "~/shared/lib/ws-client";

const chatLogger = createLogger({ domain: "CHAT", module: "chat-store" });
import type { Turn, UIMessage } from "../types";
import { createSessionStore } from "./session-store";
import { enqueuePermission } from "./notification-queue-store";

export type ChatRole = "user" | "agent";
export type PermissionMode = "ask" | "accept_edits" | "full_access";

export interface ChatMessage {
  id: string;
  role: ChatRole;
  content: string;
}

const DRAFT_KEY_PREFIX = "sakti-code:draft:";
const DEFAULT_PAGE_LIMIT = 50;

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

const [threadsByScope, setThreadsByScope] = createSignal<Record<string, ChatMessage[]>>({});
const [nextMessageNumber, setNextMessageNumber] = createSignal(1);
const [workspaceStatus, setWorkspaceStatus] = createSignal<Record<string, WorkspaceStatus>>({});
const [permissionMode, setPermissionModeSignal] = createSignal<PermissionMode>(
  (typeof localStorage !== "undefined" &&
    (localStorage.getItem("sakti-code:permission-mode") as PermissionMode | null)) ||
    "ask",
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

const handleServerEvent = (event: ServerEvent): void => {
  if (event.type === "server.error") {
    chatLogger.error("server_error", event.message, { workspaceId: event.workspaceId });
    return;
  }

  if (event.type === "turn.ack") {
    flush(() => {
      setWorkspaceStatus((prev) => ({ ...prev, [event.workspaceId]: "streaming" }));
      if (event.workspaceId === scopeKey()) {
        // Reconcile optimistic turnId on the latest live turn
        const turns = activeSessionStore.store.turns;
        const lastIdx = turns.length - 1;
        if (lastIdx >= 0 && turns[lastIdx]?.turnId === null) {
          activeSessionStore.setStore((s) => {
            const t = s.turns[lastIdx];
            if (t) {
              t.turnId = event.turnId;
              if (t.userMessage) {
                t.userMessage.id = event.userBlockId;
              }
            }
          });
        }
      }
    });
    return;
  }

  if (event.type === "turn.end") {
    flush(() => {
      setWorkspaceStatus((prev) => ({
        ...prev,
        [event.workspaceId]: "idle",
      }));
      if (event.workspaceId === scopeKey()) {
        const currentMsgId = activeSessionStore.actions.getCurrentMessageId();
        if (currentMsgId) {
          activeSessionStore.actions.finalizeMessage(currentMsgId);
        }
        activeSessionStore.actions.finalizeTurn(Date.now());
        if (event.status === "interrupted" || event.status === "cancelled") {
          const turns = activeSessionStore.store.turns;
          const lastIdx = turns.length - 1;
          if (lastIdx >= 0) {
            activeSessionStore.setStore((s) => {
              const t = s.turns[lastIdx];
              if (t) {
                t.interrupted = true;
              }
            });
          }
        }
        activeSessionStore.actions.clearCurrentMessage();
      }
    });
    return;
  }

  if (event.type === "acp.update" && event.workspaceId === scopeKey()) {
    const { payload, blockId, settled } = event;
    if (payload.kind === "text") {
      if (!activeSessionStore.actions.getCurrentMessageId()) {
        const msg: UIMessage = {
          content: "",
          id: blockId,
          isStreaming: !settled,
          parts: [],
          role: "assistant",
          timestamp: Date.now(),
        };
        activeSessionStore.actions.addAssistantMessage(msg);
      }
      activeSessionStore.actions.appendTextToken(blockId, payload.text);
      if (settled) {
        activeSessionStore.actions.finalizeMessage(blockId);
      }
    } else if (payload.kind === "thinking") {
      if (!activeSessionStore.actions.getCurrentMessageId()) {
        activeSessionStore.actions.addAssistantMessage({
          content: "",
          id: blockId,
          isStreaming: !settled,
          parts: [],
          role: "assistant",
          timestamp: Date.now(),
        });
      }
      activeSessionStore.actions.appendThinkingToken(blockId, payload.text);
    } else if (payload.kind === "tool_call") {
      const msgId = activeSessionStore.actions.getCurrentMessageId() ?? blockId;
      if (!activeSessionStore.actions.getCurrentMessageId()) {
        activeSessionStore.actions.addAssistantMessage({
          content: "",
          id: msgId,
          isStreaming: true,
          parts: [],
          role: "assistant",
          timestamp: Date.now(),
        });
      }
      if (payload.status === "pending") {
        activeSessionStore.actions.addToolCall(
          msgId,
          payload.toolCallId,
          payload.toolKind,
          { title: payload.title },
        );
      } else {
        activeSessionStore.actions.completeToolCall(
          msgId,
          payload.toolCallId,
          payload.title,
          payload.status === "error",
        );
      }
    } else if (payload.kind === "permission") {
      flush(() => {
        setWorkspaceStatus((prev) => ({ ...prev, [event.workspaceId]: "needs_approval" }));
      });
      const approveOpt = payload.options[0]?.optionId ?? "allow";
      const denyOpt = payload.options.find((o) => o.optionId.includes("reject") || o.optionId.includes("deny"))?.optionId ?? "deny";
      enqueuePermission({
        approveOptionId: approveOpt,
        denyOptionId: denyOpt,
        id: blockId,
        missionName: event.workspaceId,
        title: payload.title,
        toolCallId: payload.toolCallId,
        workspaceId: event.workspaceId,
      });
    }
  }
};

const connectChatRuntime = (client: WsClient, baseUrl: string, token: string): void => {
  unsubscribeWs?.();
  activeWsClient = client;
  activeBaseUrl = baseUrl.replace(/\/$/, "");
  activeToken = token;
  unsubscribeWs = client.onEvent(handleServerEvent);
};

const turnSummaryDtoToTurn = (dto: TurnSummaryDto): Turn => {
  // The first block persisted by createTurn is the user prompt block itself;
  // exclude it from the assistant summary so the user text isn't echoed twice.
  const assistantBlocks =
    dto.blocks.length > 0 &&
    dto.blocks[0]?.kind === "text" &&
    dto.blocks[0]?.payload.kind === "text" &&
    dto.blocks[0].payload.text === dto.userText
      ? dto.blocks.slice(1)
      : dto.blocks;

  const intermediateParts: Turn["intermediates"][number]["parts"] = [];
  for (const b of assistantBlocks) {
    if (b.payload.kind === "thinking") {
      intermediateParts.push({ type: "thinking", text: b.payload.text });
    } else if (b.payload.kind === "tool_call") {
      intermediateParts.push({
        type: "tool_call",
        toolCallId: b.payload.toolCallId,
        toolName: b.payload.title,
        input: { title: b.payload.title },
        status: b.payload.status === "completed" ? "done" : b.payload.status === "error" ? "error" : "running",
      });
    }
  }

  const intermediates: UIMessage[] =
    intermediateParts.length > 0
      ? [
          {
            content: "",
            id: `${dto.id}-intermediates`,
            isStreaming: false,
            parts: intermediateParts,
            role: "assistant",
            timestamp: Date.now(),
          },
        ]
      : [];

  const textContent = assistantBlocks
    .filter((b) => b.kind === "text" && b.payload.kind === "text")
    .map((b) => (b.payload.kind === "text" ? b.payload.text : ""))
    .join("");

  const summary: UIMessage | null =
    textContent.length > 0
      ? {
          content: textContent,
          id: `${dto.id}-summary`,
          isStreaming: dto.status === "streaming",
          parts: [{ type: "text", text: textContent }],
          role: "assistant",
          timestamp: Date.now(),
        }
      : null;

  return {
    endedAt: dto.status === "streaming" ? null : Date.now(),
    error: dto.status === "error" ? "Turn failed" : null,
    id: dto.id,
    interrupted: dto.status === "interrupted",
    intermediateCount: intermediates.length,
    intermediates,
    intermediatesLoaded: true,
    loadedMessageIds: [],
    startedAt: Date.now(),
    summary,
    turnId: dto.id,
    userMessage: {
      content: dto.userText,
      id: `${dto.id}-user`,
      isStreaming: false,
      parts: [{ type: "text", text: dto.userText }],
      role: "user",
      timestamp: Date.now(),
    },
    working: dto.status === "streaming",
  };
};

const fetchTurnsPage = async (
  workspaceId: string,
  beforeSeq?: number,
): Promise<{ turns: Turn[]; nextBeforeSeq: number | null }> => {
  if (!activeBaseUrl || typeof fetch === "undefined") {
    return { turns: [], nextBeforeSeq: null };
  }
  const url = new URL(`${activeBaseUrl}/workspaces/${encodeURIComponent(workspaceId)}/turns`);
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
      chatLogger.warn("fetch_turns_failed", { status: res.status, workspaceId });
      return { turns: [], nextBeforeSeq: null };
    }
    const data = (await res.json()) as {
      turns?: (TurnSummaryDto | Turn)[];
      nextBeforeSeq?: number | null;
    };
    const mapped = (data.turns ?? []).map((t) =>
      "userText" in t ? turnSummaryDtoToTurn(t) : t,
    );
    chatLogger.info("fetch_turns", { count: mapped.length, status: res.status, workspaceId });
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

const lastUserMessageForWorkspace = (workspaceId: string): string | undefined => {
  const key = `${workspaceId}`;
  const messages = threadsByScope()[key] ?? EXAMPLE_THREAD;
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    if (messages[i]?.role === "user") {
      return messages[i]?.content;
    }
  }
  return undefined;
};

export {
  activeSessionStore,
  connectChatRuntime,
  getDraft,
  hasMoreTurns,
  lastUserMessageForWorkspace,
  loadOlderTurns,
  permissionMode,
  resetChat,
  sendMessage,
  setDraft,
  setPermissionMode,
  switchWorkspace,
  thread,
  workspaceStatus,
};
