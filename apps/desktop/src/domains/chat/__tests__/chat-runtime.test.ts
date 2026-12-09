import type { ServerEvent } from "@sakti-code/server";
import { fireEvent, render } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { WsClient } from "~/shared/lib/ws-client";

import { SessionTurn } from "../components/timeline/session-turn";
import {
  activeSessionStore,
  connectChatRuntime,
  getDraft,
  hasMoreTurns,
  loadOlderTurns,
  replyPermission,
  resetChat,
  sendMessage,
  setDraft,
  setPermissionMode,
  switchWorkspace,
  workspaceStatus,
} from "../stores/chat-store";
import {
  permissionQueue,
  resetNotificationQueues,
} from "../stores/notification-queue-store";
import { seedActiveChatScope } from "./seed-active-scope";

const createMockWsClient = () => {
  const listeners = new Set<(event: ServerEvent) => void>();
  const sent: unknown[] = [];
  const subscribed: string[] = [];

  const client: WsClient = {
    connect: vi.fn(),
    disconnect: vi.fn(),
    getLastSeq: () => 0,
    getState: () => "connected",
    onEvent(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    onStateChange: () => () => {},
    send(cmd) {
      sent.push(cmd);
      return true;
    },
    setLastSeq: vi.fn(),
    subscribe(workspaceId) {
      subscribed.push(workspaceId);
    },
  };

  return {
    client,
    emit: (event: ServerEvent) => {
      for (const listener of listeners) {
        listener(event);
      }
    },
    sent,
    subscribed,
  };
};

describe("chat-store runtime & active-only RAM", () => {
  beforeEach(() => {
    resetChat();
    resetNotificationQueues();
    setPermissionMode("ask");
    if (typeof localStorage !== "undefined") {
      localStorage.clear();
    }
    seedActiveChatScope();
  });

  it("evicts previous workspace turns on switchWorkspace and loads latest 50 + beforeSeq", async () => {
    const mock = createMockWsClient();
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce({
        json: async () => ({
          nextBeforeSeq: 10,
          turns: [
            {
              id: "t-new",
              intermediates: [],
              intermediateCount: 0,
              intermediatesLoaded: false,
              loadedMessageIds: [],
              summary: null,
              turnId: "t-new",
              startedAt: 2,
              endedAt: 3,
              error: null,
              userMessage: null,
              working: false,
            },
          ],
        }),
        ok: true,
      })
      .mockResolvedValueOnce({
        json: async () => ({
          nextBeforeSeq: null,
          turns: [
            {
              id: "t-old",
              intermediates: [],
              intermediateCount: 0,
              intermediatesLoaded: false,
              loadedMessageIds: [],
              summary: null,
              turnId: "t-old",
              startedAt: 1,
              endedAt: 2,
              error: null,
              userMessage: null,
              working: false,
            },
          ],
        }),
        ok: true,
      });
    vi.stubGlobal("fetch", fetchMock);

    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    sendMessage("old workspace message");
    expect(activeSessionStore.store.turns).toHaveLength(1);

    await switchWorkspace("ws-2");
    expect(mock.subscribed).toContain("ws-2");
    expect(activeSessionStore.store.turns.map((t) => t.id)).toEqual(["t-new"]);
    expect(hasMoreTurns()).toBe(true);

    await loadOlderTurns("ws-2");
    expect(activeSessionStore.store.turns.map((t) => t.id)).toEqual([
      "t-old",
      "t-new",
    ]);
    expect(hasMoreTurns()).toBe(false);

    vi.unstubAllGlobals();
  });

  it("reconciles optimistic send with turn.ack and updates global workspaceStatus", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    sendMessage("Hello server");
    expect(activeSessionStore.store.turns[0]?.turnId).toBeNull();

    mock.emit({
      seq: 1,
      turnId: "server-turn-1",
      type: "turn.ack",
      userBlockId: "server-user-1",
      workspaceId: "ws-other",
    });
    expect(workspaceStatus()["ws-other"]).toBe("streaming");

    mock.emit({
      seq: 2,
      status: "completed",
      turnId: "server-turn-1",
      type: "turn.end",
      workspaceId: "ws-other",
    });
    expect(workspaceStatus()["ws-other"]).toBe("idle");
  });

  it("persists unsent composer drafts per workspaceId in localStorage", () => {
    setDraft("ws-a", "draft A");
    setDraft("ws-b", "draft B");
    expect(getDraft("ws-a")).toBe("draft A");
    expect(getDraft("ws-b")).toBe("draft B");

    setDraft("ws-a", "");
    expect(getDraft("ws-a")).toBe("");
  });

  it("renders persisted thinking and tool_call blocks inside SessionTurn when expanded", async () => {
    const mock = createMockWsClient();
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValueOnce({
        json: async () => ({
          nextBeforeSeq: null,
          turns: [
            {
              blocks: [
                {
                  createdAt: "2026-12-04 16:13:12",
                  id: "b1",
                  kind: "text",
                  payload: { kind: "text", text: "list files in this repo" },
                  seq: 52,
                  status: "settled",
                  updatedAt: "2026-12-04 16:13:12",
                },
                {
                  createdAt: "2026-12-04 16:13:19",
                  id: "b2",
                  kind: "thinking",
                  payload: {
                    kind: "thinking",
                    text: "The user wants files listed.",
                  },
                  seq: 53,
                  status: "streaming",
                  updatedAt: "2026-12-04 20:51:41",
                },
                {
                  createdAt: "2026-12-04 16:13:19",
                  id: "b3",
                  kind: "tool_call",
                  payload: {
                    kind: "tool_call",
                    status: "pending",
                    title: "bash: ls /home/eekrain/CODE/sakti-code-new",
                    toolCallId: "tc-1",
                    toolKind: "other",
                  },
                  seq: 54,
                  status: "streaming",
                  updatedAt: "2026-12-04 20:51:41",
                },
              ],
              completedAt: null,
              createdAt: "2026-12-04 16:13:12",
              id: "turn-51",
              seq: 51,
              status: "interrupted",
              userText: "list files in this repo",
            },
          ],
        }),
        ok: true,
      })
    );

    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    await switchWorkspace("ws-db");

    const { container, getByText } = render(() =>
      SessionTurn({
        sessionId: "ws-db",
        turn: () => activeSessionStore.store.turns[0]!,
      })
    );

    fireEvent.click(getByText(/Interrupted after 7s/u));
    flush();

    expect(activeSessionStore.store.turns[0]?.userMessage?.timestamp).toBe(
      Date.UTC(2026, 11, 4, 16, 13, 12)
    );
    expect(
      container.querySelector('[data-component="timeline-renderer"]')?.children
        .length
    ).toBeGreaterThan(0);
    vi.unstubAllGlobals();
  });

  it("parses SQLite UTC timestamps and completedAt for persisted turn durations and footers", async () => {
    const mock = createMockWsClient();
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValueOnce({
        json: async () => ({
          nextBeforeSeq: null,
          turns: [
            {
              blocks: [
                {
                  createdAt: "2026-12-04 15:33:17",
                  id: "b1",
                  kind: "text",
                  payload: { kind: "text", text: "hi" },
                  seq: 48,
                  status: "settled",
                  updatedAt: "2026-12-04 15:33:17",
                },
                {
                  createdAt: "2026-12-04 15:33:19",
                  id: "b2",
                  kind: "thinking",
                  payload: { kind: "thinking", text: "Thinking deeply" },
                  seq: 49,
                  status: "settled",
                  updatedAt: "2026-12-04 15:33:26",
                },
                {
                  createdAt: "2026-12-04 15:33:19",
                  id: "b3",
                  kind: "text",
                  payload: { kind: "text", text: "Hello!" },
                  seq: 50,
                  status: "settled",
                  updatedAt: "2026-12-04 15:33:26",
                },
              ],
              completedAt: "2026-12-04 15:33:26",
              createdAt: "2026-12-04 15:33:17",
              id: "turn-47",
              seq: 47,
              status: "completed",
              userText: "hi",
            },
          ],
        }),
        ok: true,
      })
    );

    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    await switchWorkspace("ws-db-utc");

    const turn = activeSessionStore.store.turns[0];
    if (!turn) {
      throw new Error("turn missing");
    }
    expect(turn.startedAt).toBe(Date.UTC(2026, 11, 4, 15, 33, 17));
    expect(turn.endedAt).toBe(Date.UTC(2026, 11, 4, 15, 33, 26));
    expect(turn.userMessage?.timestamp).toBe(Date.UTC(2026, 11, 4, 15, 33, 17));
    expect(turn.summary?.timestamp).toBe(Date.UTC(2026, 11, 4, 15, 33, 26));

    const { getByText } = render(() =>
      SessionTurn({
        sessionId: "ws-db-utc",
        turn: () => activeSessionStore.store.turns[0] ?? turn,
      })
    );
    expect(getByText(/Worked for 9s/u)).toBeTruthy();
    vi.unstubAllGlobals();
  });

  it("renders 'Working for' header on live send and renders server.error when harness exits", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    sendMessage("try list the dirs");
    const liveTurn = activeSessionStore.store.turns[0];
    if (!liveTurn) {
      throw new Error("live turn missing");
    }

    const { getByText } = render(() =>
      SessionTurn({
        sessionId: "sakti-code:plan",
        turn: () => activeSessionStore.store.turns[0] ?? liveTurn,
      })
    );

    expect(getByText(/Working for/u)).toBeTruthy();

    mock.emit({
      message: "harness process exited",
      type: "server.error",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      seq: 2,
      status: "error",
      turnId: "turn-err-1",
      type: "turn.end",
      workspaceId: "sakti-code:plan",
    });
    flush();

    expect(getByText("harness process exited")).toBeTruthy();
  });

  it("switches blockId cleanly from thinking/tool_call to final text and resolves bash tool title", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    sendMessage("list files in this repo");
    mock.emit({
      seq: 1,
      timestamp: 1000,
      turnId: "turn-live-1",
      type: "turn.ack",
      userBlockId: "block-user-1",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      blockId: "block-think-1",
      payload: { kind: "thinking", text: "Let me list files." },
      seq: 2,
      settled: false,
      turnId: "turn-live-1",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      blockId: "block-tool-1",
      payload: {
        kind: "tool_call",
        status: "pending",
        title: "bash: ls /repo",
        toolCallId: "tc-live-1",
        toolKind: "command",
      },
      seq: 3,
      settled: false,
      turnId: "turn-live-1",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      blockId: "block-tool-1",
      payload: {
        kind: "tool_call",
        status: "completed",
        title: "bash: ls /repo",
        toolCallId: "tc-live-1",
        toolKind: "command",
      },
      seq: 4,
      settled: true,
      turnId: "turn-live-1",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      blockId: "block-text-1",
      payload: { kind: "text", text: "Here is the directory list." },
      seq: 5,
      settled: false,
      turnId: "turn-live-1",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      seq: 6,
      status: "completed",
      timestamp: 5000,
      turnId: "turn-live-1",
      type: "turn.end",
      workspaceId: "sakti-code:plan",
    });
    flush();

    const turn = activeSessionStore.store.turns[0];
    if (!turn) {
      throw new Error("live turn missing");
    }
    expect(turn.summary?.content).toBe("Here is the directory list.");
    expect(turn.intermediates).toHaveLength(1);

    const { container, getByText } = render(() =>
      SessionTurn({
        sessionId: "sakti-code:plan",
        turn: () => activeSessionStore.store.turns[0] ?? turn,
      })
    );

    expect(getByText("Here is the directory list.")).toBeTruthy();
    fireEvent.click(getByText(/Worked for 4s/u));
    flush();
    const toolRows = container.querySelectorAll('[data-slot="summary-main"]');
    expect(toolRows).toHaveLength(1);
    expect(toolRows[0]?.textContent).toBe("ls /repo");
    const rowEl = container.querySelector(
      '[data-component="tool-summary-row"]'
    );
    expect(rowEl?.textContent).toContain("Ran");
    expect(rowEl?.textContent).toContain("ls /repo");
  });

  it("enqueues permission in ask mode, replies cleanly, and auto-approves in full_access mode", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    sendMessage("run command");

    mock.emit({
      blockId: "perm-1",
      payload: {
        kind: "permission",
        options: [
          { label: "Allow once", optionId: "allow_once" },
          { label: "Allow always", optionId: "allow_always" },
          { label: "Deny", optionId: "reject_once" },
        ],
        title: "bash: ls /repo",
        toolCallId: "tc-1",
      },
      seq: 2,
      settled: false,
      turnId: "turn-1",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });

    expect(permissionQueue()).toHaveLength(1);
    const queued = permissionQueue()[0];
    if (!queued) {
      throw new Error("permission not queued");
    }
    expect(queued.approveOptionId).toBe("allow_once");
    expect(queued.approveAlwaysOptionId).toBe("allow_always");

    replyPermission(queued, queued.approveOptionId);
    expect(permissionQueue()).toHaveLength(0);
    expect(mock.sent).toContainEqual({
      optionId: "allow_once",
      permissionId: "perm-1",
      type: "permission.reply",
    });

    setPermissionMode("full_access");
    mock.emit({
      blockId: "perm-2",
      payload: {
        kind: "permission",
        options: [
          { label: "Allow once", optionId: "allow_once" },
          { label: "Allow always", optionId: "allow_always" },
        ],
        title: "bash: pwd",
        toolCallId: "tc-2",
      },
      seq: 3,
      settled: false,
      turnId: "turn-1",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });

    expect(permissionQueue()).toHaveLength(0);
    expect(mock.sent).toContainEqual({
      optionId: "allow_always",
      permissionId: "perm-2",
      type: "permission.reply",
    });
  });

  it("keeps intermediate prose and parallel tool calls inside Worked for Xs, leaving only final summary outside", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    sendMessage("run multi-step");
    mock.emit({
      seq: 1,
      timestamp: 1000,
      turnId: "turn-ms-1",
      type: "turn.ack",
      userBlockId: "u-1",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      blockId: "b-think-1",
      payload: { kind: "thinking", text: "Planning approach." },
      seq: 2,
      settled: false,
      turnId: "turn-ms-1",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      blockId: "b-text-1",
      payload: { kind: "text", text: "Sure — running tools now." },
      seq: 3,
      settled: false,
      turnId: "turn-ms-1",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      blockId: "b-tool-1",
      payload: {
        kind: "tool_call",
        status: "pending",
        title: "bash: pwd",
        toolCallId: "tc-a",
        toolKind: "command",
      },
      seq: 4,
      settled: false,
      turnId: "turn-ms-1",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      blockId: "b-tool-2",
      payload: {
        kind: "tool_call",
        status: "pending",
        title: "Reading package.json",
        toolCallId: "tc-b",
        toolKind: "read",
      },
      seq: 5,
      settled: false,
      turnId: "turn-ms-1",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      blockId: "b-tool-1",
      payload: {
        kind: "tool_call",
        output: "/repo",
        status: "completed",
        title: "bash: pwd",
        toolCallId: "tc-a",
        toolKind: "command",
      },
      seq: 4,
      settled: true,
      turnId: "turn-ms-1",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      blockId: "b-tool-2",
      payload: {
        kind: "tool_call",
        output: "{}",
        status: "completed",
        title: "Reading package.json",
        toolCallId: "tc-b",
        toolKind: "read",
      },
      seq: 5,
      settled: true,
      turnId: "turn-ms-1",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      blockId: "b-text-2",
      payload: { kind: "text", text: "All done — here is the summary." },
      seq: 6,
      settled: false,
      turnId: "turn-ms-1",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      seq: 7,
      status: "completed",
      timestamp: 8000,
      turnId: "turn-ms-1",
      type: "turn.end",
      workspaceId: "sakti-code:plan",
    });
    flush();

    const turn = activeSessionStore.store.turns[0];
    if (!turn) {
      throw new Error("turn missing");
    }
    expect(turn.summary?.content).toBe("All done — here is the summary.");
    expect(turn.summary?.parts).toHaveLength(1);
    expect(turn.summary?.parts[0]?.type).toBe("text");

    const { container, getByText, queryByText } = render(() =>
      SessionTurn({
        sessionId: "sakti-code:plan",
        turn: () => activeSessionStore.store.turns[0] ?? turn,
      })
    );

    expect(getByText("All done — here is the summary.")).toBeTruthy();
    // Intermediate preamble and tools stay collapsed inside Worked for Xs.
    expect(queryByText("Sure — running tools now.")).toBeNull();
    expect(
      container.querySelectorAll('[data-component="tool-summary-row"]')
    ).toHaveLength(0);

    fireEvent.click(getByText(/Worked for 7s/u));
    flush();

    expect(getByText("Sure — running tools now.")).toBeTruthy();
    expect(
      container.querySelectorAll('[data-component="tool-summary-row"]')
    ).toHaveLength(2);
  });

  it("loads persisted multi-step turns with intermediate text and tools inside intermediates", async () => {
    const mock = createMockWsClient();
    vi.stubGlobal(
      "fetch",
      vi.fn().mockResolvedValueOnce({
        json: async () => ({
          nextBeforeSeq: null,
          turns: [
            {
              blocks: [
                {
                  createdAt: "2026-12-06T09:00:00.000Z",
                  id: "u-1",
                  kind: "text",
                  payload: { kind: "text", text: "check repo" },
                  seq: 1,
                  status: "settled",
                  updatedAt: "2026-12-06T09:00:00.000Z",
                },
                {
                  createdAt: "2026-12-06T09:00:01.000Z",
                  id: "t-1",
                  kind: "thinking",
                  payload: { kind: "thinking", text: "Checking files" },
                  seq: 2,
                  status: "settled",
                  updatedAt: "2026-12-06T09:00:02.000Z",
                },
                {
                  createdAt: "2026-12-06T09:00:02.000Z",
                  id: "txt-1",
                  kind: "text",
                  payload: { kind: "text", text: "Running ls first." },
                  seq: 3,
                  status: "settled",
                  updatedAt: "2026-12-06T09:00:02.000Z",
                },
                {
                  createdAt: "2026-12-06T09:00:03.000Z",
                  id: "tc-1",
                  kind: "tool_call",
                  payload: {
                    kind: "tool_call",
                    status: "completed",
                    title: "bash: ls",
                    toolCallId: "tc-1",
                    toolKind: "command",
                  },
                  seq: 4,
                  status: "settled",
                  updatedAt: "2026-12-06T09:00:04.000Z",
                },
                {
                  createdAt: "2026-12-06T09:00:05.000Z",
                  id: "txt-2",
                  kind: "text",
                  payload: { kind: "text", text: "Done checking repo." },
                  seq: 5,
                  status: "settled",
                  updatedAt: "2026-12-06T09:00:06.000Z",
                },
              ],
              completedAt: "2026-12-06T09:00:06.000Z",
              createdAt: "2026-12-06T09:00:00.000Z",
              id: "turn-persisted-ms",
              seq: 1,
              status: "completed",
              userText: "check repo",
            },
          ],
        }),
        ok: true,
      })
    );

    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    await switchWorkspace("ws-persisted-ms");

    const turn = activeSessionStore.store.turns[0];
    if (!turn) {
      throw new Error("turn missing");
    }
    expect(turn.summary?.content).toBe("Done checking repo.");
    expect(turn.intermediates[0]?.parts.map((p) => p.type)).toEqual([
      "thinking",
      "text",
      "tool_call",
    ]);
    vi.unstubAllGlobals();
  });

  it("finalizes the thinking part when its block settles mid-turn, while the turn keeps streaming", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    sendMessage("settle my thoughts");
    mock.emit({
      seq: 1,
      timestamp: 1000,
      turnId: "turn-think-settle",
      type: "turn.ack",
      userBlockId: "u-ts-1",
      workspaceId: "sakti-code:plan",
    });
    mock.emit({
      blockId: "b-ts-think",
      payload: { kind: "thinking", text: "Pondering deeply." },
      seq: 2,
      settled: false,
      turnId: "turn-think-settle",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });
    // The server settles the thinking block mid-turn; no other part follows it.
    mock.emit({
      blockId: "b-ts-think",
      payload: { kind: "thinking", text: "" },
      seq: 2,
      settled: true,
      turnId: "turn-think-settle",
      type: "acp.update",
      workspaceId: "sakti-code:plan",
    });
    flush();

    const turn = activeSessionStore.store.turns[0];
    if (!turn) {
      throw new Error("turn missing");
    }
    // Only the thought ended — the turn itself is still streaming.
    expect(turn.endedAt).toBeNull();

    const parts = [
      ...(turn.summary?.parts ?? []),
      ...turn.intermediates.flatMap((m) => m.parts),
    ];
    const thinking = parts.find((p) => p.type === "thinking");
    if (thinking?.type !== "thinking") {
      throw new Error("thinking part missing");
    }
    // isActive() in ThinkingStep (which drives the streaming caret) requires
    // endedAt === undefined; the settle must set it so the caret stops.
    expect(thinking.endedAt).toBeDefined();
    expect(thinking.isStreaming).toBe(false);
    // The empty settle delta must not leave an empty part behind.
    expect(parts.some((p) => p.type === "text" && p.text === "")).toBe(false);
  });
});
