import type { ServerEvent } from "@sakti-code/server";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import {
  planWorkspaceIdFor,
  setActiveWorkspaceId,
} from "~/domains/workspace/stores/workspace-store";
import type { WsClient } from "~/shared/lib/ws-client";

import {
  activeSessionStore,
  cancelTurn,
  connectChatRuntime,
  queuedPrompts,
  removeQueuedMessage,
  resetChat,
  resumeInterruptedWorkspaces,
  sendMessage,
  steerQueuedMessage,
  thread,
  workspaceStatus,
} from "../stores/chat-store";
import {
  interruptedMissions,
  permissionQueue,
  resetNotificationQueues,
} from "../stores/notification-queue-store";

const ACTIVE_SCOPE = "sakti-code:plan";

/**
 * Runs one optimistic turn (send + ack + completed end) so the next
 * `turn.ack` the test emits is server-initiated with nothing to bind to.
 */
const runCompletedTurn = (
  mock: ReturnType<typeof createMockWsClient>
): void => {
  sendMessage("first message");
  mock.emit({
    seq: 1,
    timestamp: 1000,
    turnId: "turn-1",
    type: "turn.ack",
    userBlockId: "u-1",
    workspaceId: ACTIVE_SCOPE,
  });
  mock.emit({
    seq: 2,
    status: "completed",
    timestamp: 1000,
    turnId: "turn-1",
    type: "turn.end",
    workspaceId: ACTIVE_SCOPE,
  });
  flush();
};

const createMockWsClient = () => {
  const listeners = new Set<(event: ServerEvent) => void>();
  const sent: unknown[] = [];

  const client: WsClient = {
    connect: vi.fn<() => void>(),
    disconnect: vi.fn<() => void>(),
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
    setLastSeq: vi.fn<(workspaceId: string, seq: number) => void>(),
    subscribe: vi.fn<(workspaceId: string) => void>(),
  };

  return {
    client,
    emit: (event: ServerEvent) => {
      for (const listener of listeners) {
        listener(event);
      }
    },
    sent,
  };
};

describe("chat queue / steer / cancel / resume controls", () => {
  beforeEach(() => {
    resetChat();
    resetNotificationQueues();
    setActiveProjectId("sakti-code");
    setActiveWorkspaceId(planWorkspaceIdFor("sakti-code"));
    flush();
  });

  it("sends chat.send when the workspace is idle", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    sendMessage("idle message");
    flush();

    expect(mock.sent).toContainEqual({
      type: "chat.send",
      workspaceId: ACTIVE_SCOPE,
      text: "idle message",
    });
  });

  it("queues via chat.queue while streaming and does not touch the thread", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    // A first send starts the turn (optimistic thread entry + chat.send).
    sendMessage("first message");
    mock.emit({
      seq: 1,
      turnId: "turn-1",
      type: "turn.ack",
      userBlockId: "u-1",
      workspaceId: ACTIVE_SCOPE,
    });
    flush();
    expect(workspaceStatus()[ACTIVE_SCOPE]).toBe("streaming");

    const before = thread().length;
    sendMessage("queued while streaming");
    flush();

    expect(mock.sent).toContainEqual({
      type: "chat.queue",
      workspaceId: ACTIVE_SCOPE,
      text: "queued while streaming",
    });
    // Queued messages are not turns: the thread stays untouched.
    expect(thread()).toHaveLength(before);
  });

  it("also queues while a permission is pending (needs_approval)", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    mock.emit({
      seq: 1,
      turnId: "turn-1",
      type: "turn.ack",
      userBlockId: "u-1",
      workspaceId: ACTIVE_SCOPE,
    });
    flush();

    sendMessage("queued behind permission");
    expect(mock.sent).toContainEqual(
      expect.objectContaining({ type: "chat.queue" })
    );
  });

  it("stores queue.updated snapshots per workspace and exposes them for the active scope", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    mock.emit({
      type: "queue.updated",
      workspaceId: ACTIVE_SCOPE,
      messages: [
        {
          id: "q-1",
          workspaceId: ACTIVE_SCOPE,
          position: 1,
          text: "first follow-up",
          createdAt: "2026-12-06T10:00:00.000Z",
        },
      ],
    });
    mock.emit({
      type: "queue.updated",
      workspaceId: "ws-other",
      messages: [
        {
          id: "q-2",
          workspaceId: "ws-other",
          position: 1,
          text: "other workspace follow-up",
          createdAt: "2026-12-06T10:00:01.000Z",
        },
      ],
    });
    flush();

    expect(queuedPrompts().map((m) => m.text)).toStrictEqual([
      "first follow-up",
    ]);
  });

  it("surfaces interrupted.summary as the Resume All toast and workspace status", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    mock.emit({
      type: "interrupted.summary",
      workspaces: [
        {
          workspaceId: ACTIVE_SCOPE,
          workspaceName: "Plan",
          turnId: "turn-i-1",
          seq: 3,
          userText: "half-finished task",
        },
      ],
    });
    flush();

    expect(interruptedMissions()).toStrictEqual([
      { turnId: "turn-i-1", workspaceId: ACTIVE_SCOPE },
    ]);
    expect(workspaceStatus()[ACTIVE_SCOPE]).toBe("interrupted");

    mock.emit({ type: "interrupted.summary", workspaces: [] });
    flush();
    expect(interruptedMissions()).toStrictEqual([]);
    expect(workspaceStatus()[ACTIVE_SCOPE]).toBe("idle");
  });

  it("clears permission cards for a workspace when its turn ends", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    mock.emit({
      blockId: "perm-1",
      payload: {
        kind: "permission",
        options: [{ label: "Allow once", optionId: "allow_once" }],
        title: "bash: ls",
        toolCallId: "tc-1",
      },
      seq: 2,
      settled: false,
      turnId: "turn-1",
      type: "acp.update",
      workspaceId: ACTIVE_SCOPE,
    });
    flush();
    expect(permissionQueue()).toHaveLength(1);

    mock.emit({
      seq: 3,
      status: "cancelled",
      turnId: "turn-1",
      type: "turn.end",
      workspaceId: ACTIVE_SCOPE,
    });
    flush();
    expect(permissionQueue()).toHaveLength(0);
  });

  it("sends chat.cancel for the active workspace on cancelTurn", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    cancelTurn();
    expect(mock.sent).toContainEqual({
      type: "chat.cancel",
      workspaceId: ACTIVE_SCOPE,
    });
  });

  it("steers the head queue item without an id and specific items by id", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    steerQueuedMessage();
    expect(mock.sent).toContainEqual({
      type: "chat.steer",
      workspaceId: ACTIVE_SCOPE,
    });

    steerQueuedMessage("q-42");
    expect(mock.sent).toContainEqual({
      type: "chat.steer",
      workspaceId: ACTIVE_SCOPE,
      messageId: "q-42",
    });
  });

  it("removes queued messages and resumes all interrupted workspaces", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    removeQueuedMessage("q-7");
    expect(mock.sent).toContainEqual({
      type: "chat.queueDelete",
      messageId: "q-7",
    });

    resumeInterruptedWorkspaces();
    expect(mock.sent).toContainEqual({ type: "workspace.resume" });
  });

  it("binds an optimistic send to its turn.ack (userBlockId + turnId)", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    runCompletedTurn(mock);
    const { turns } = activeSessionStore.store;
    expect(turns).toHaveLength(1);
    expect(turns[0]?.turnId).toBe("turn-1");
    expect(turns[0]?.userMessage?.id).toBe("u-1");
    expect(turns[0]?.userMessage?.content).toBe("first message");
    expect(turns[0]?.startedAt).toBe(1000);
  });

  it("opens a distinct second turn for a server-initiated turn.ack carrying userText", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    // First turn via the optimistic path: pre-created locally, then bound.
    runCompletedTurn(mock);

    // Server-initiated turn (auto-drain / steer / workspace.resume): the ack
    // arrives with no optimistic turn to bind to and must open its own turn.
    mock.emit({
      seq: 3,
      timestamp: 2000,
      turnId: "turn-2",
      type: "turn.ack",
      userBlockId: "u-2",
      userText: "steered follow-up",
      workspaceId: ACTIVE_SCOPE,
    });
    flush();

    const { turns } = activeSessionStore.store;
    expect(turns).toHaveLength(2);
    expect(turns[1]?.turnId).toBe("turn-2");
    expect(turns[1]?.startedAt).toBe(2000);
    expect(turns[1]?.userMessage?.content).toBe("steered follow-up");
    expect(turns[0]?.turnId).toBe("turn-1");
  });

  it("lands agent deltas on the server-initiated turn and finalizes it", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    runCompletedTurn(mock);
    mock.emit({
      seq: 3,
      timestamp: 2000,
      turnId: "turn-2",
      type: "turn.ack",
      userBlockId: "u-2",
      userText: "steered follow-up",
      workspaceId: ACTIVE_SCOPE,
    });
    flush();

    const { turns } = activeSessionStore.store;
    expect(turns[1]?.userMessage?.id).toBe("u-2");
    expect(turns[1]?.userMessage?.parts).toStrictEqual([
      { type: "text", text: "steered follow-up" },
    ]);

    // Agent deltas land on the new turn, not on the previous one.
    mock.emit({
      blockId: "b-2",
      payload: { kind: "text", text: "agent reply" },
      seq: 4,
      settled: false,
      turnId: "turn-2",
      type: "acp.update",
      workspaceId: ACTIVE_SCOPE,
    });
    flush();
    expect(turns[1]?.summary?.content).toBe("agent reply");
    expect(turns[0]?.summary ?? null).toBeNull();

    mock.emit({
      seq: 5,
      status: "completed",
      timestamp: 3000,
      turnId: "turn-2",
      type: "turn.end",
      workspaceId: ACTIVE_SCOPE,
    });
    flush();
    expect(activeSessionStore.store.turns[1]?.working).toBeFalsy();
  });

  it("still opens a turn for a server-initiated ack without userText (older server)", () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    mock.emit({
      seq: 1,
      turnId: "turn-r-1",
      type: "turn.ack",
      userBlockId: "u-r-1",
      workspaceId: ACTIVE_SCOPE,
    });
    flush();

    const { turns } = activeSessionStore.store;
    expect(turns).toHaveLength(1);
    expect(turns[0]?.turnId).toBe("turn-r-1");
    expect(turns[0]?.userMessage?.content).toBe("");
  });
});
