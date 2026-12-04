import type { ServerEvent } from "@sakti-code/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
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
import type { WsClient } from "~/shared/lib/ws-client";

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
          turns: [{ id: "t-new", intermediates: [], intermediateCount: 0, intermediatesLoaded: false, loadedMessageIds: [], summary: null, turnId: "t-new", startedAt: 2, endedAt: 3, error: null, userMessage: null, working: false }],
        }),
        ok: true,
      })
      .mockResolvedValueOnce({
        json: async () => ({
          nextBeforeSeq: null,
          turns: [{ id: "t-old", intermediates: [], intermediateCount: 0, intermediatesLoaded: false, loadedMessageIds: [], summary: null, turnId: "t-old", startedAt: 1, endedAt: 2, error: null, userMessage: null, working: false }],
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
    expect(activeSessionStore.store.turns.map((t) => t.id)).toEqual(["t-old", "t-new"]);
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
});
