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
  resetChat,
  sendMessage,
  setDraft,
  switchWorkspace,
  workspaceStatus,
} from "../stores/chat-store";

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
    if (typeof localStorage !== "undefined") {
      localStorage.clear();
    }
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
});
