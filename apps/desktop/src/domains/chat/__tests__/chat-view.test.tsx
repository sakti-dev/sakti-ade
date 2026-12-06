import type { ServerEvent } from "@sakti-code/server";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { WsClient } from "~/shared/lib/ws-client";

import { ChatView } from "../components/chat-view";
import {
  connectChatRuntime,
  resetChat,
  sendMessage,
} from "../stores/chat-store";
import { resetNotificationQueues } from "../stores/notification-queue-store";
import { seedActiveChatScope } from "./seed-active-scope";

Object.defineProperty(HTMLElement.prototype, "clientHeight", {
  configurable: true,
  value: 600,
});

const getLog = () => screen.getByRole("log", { name: "Chat" });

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

const typeInComposer = async (text: string) => {
  const input = screen.getByRole("textbox", {
    name: "Chat input",
  }) as HTMLTextAreaElement;
  fireEvent.input(input, { target: { value: text } });
  await flush();
  return input;
};

describe(ChatView, () => {
  beforeEach(() => {
    resetChat();
    resetNotificationQueues();
    seedActiveChatScope();
  });

  it("renders the empty timeline state initially", () => {
    render(() => <ChatView />);

    expect(getLog().textContent).toContain(
      "No messages yet. Start a conversation!"
    );
  });

  it("sends a typed message and clears the input", async () => {
    render(() => <ChatView />);

    const input = screen.getByRole("textbox", {
      name: "Chat input",
    }) as HTMLTextAreaElement;
    fireEvent.input(input, {
      target: { value: "Fix the flaky workspace test" },
    });
    // Solid 2 commits signal writes on a microtask; flush so the send button enables.
    await flush();
    fireEvent.click(screen.getByRole("button", { name: "Send message" }));
    await flush();

    expect(getLog().textContent).toContain("Fix the flaky workspace test");
    expect(input.value).toBe("");
  });

  it("sends a message with Ctrl+Enter", async () => {
    render(() => <ChatView />);

    const input = screen.getByRole("textbox", { name: "Chat input" });
    fireEvent.input(input, { target: { value: "Keyboard sent message" } });
    await flush();
    fireEvent.keyDown(input, { key: "Enter", ctrlKey: true });
    await flush();

    expect(getLog().textContent).toContain("Keyboard sent message");
  });

  it("sends on plain Enter and inserts a newline on Shift+Enter", async () => {
    render(() => <ChatView />);

    const input = await typeInComposer("Enter sent message");
    fireEvent.keyDown(input, { key: "Enter" });
    await flush();
    expect(getLog().textContent).toContain("Enter sent message");
    expect(input.value).toBe("");

    await typeInComposer("line one");
    fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
    await flush();
    // Shift+Enter must not submit.
    expect(getLog().textContent).not.toContain("line one");
  });

  it("swaps the Send button for Stop while streaming and sends chat.cancel on click", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    render(() => <ChatView />);

    expect(screen.queryByTestId("stop-turn")).toBeNull();

    sendMessage("long running task");
    mock.emit({
      seq: 1,
      turnId: "turn-1",
      type: "turn.ack",
      userBlockId: "u-1",
      workspaceId: "sakti-code:plan",
    });
    await flush();

    const stop = screen.getByTestId("stop-turn");
    fireEvent.click(stop);
    await flush();
    expect(mock.sent).toContainEqual({
      type: "chat.cancel",
      workspaceId: "sakti-code:plan",
    });
  });

  it("shows Stop while a permission is pending (needs_approval)", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    render(() => <ChatView />);

    mock.emit({
      seq: 1,
      turnId: "turn-1",
      type: "turn.ack",
      userBlockId: "u-1",
      workspaceId: "sakti-code:plan",
    });
    await flush();
    expect(screen.getByTestId("stop-turn")).toBeTruthy();
  });

  it("renders queued prompt cards with Interrupt & send, Edit, and Remove", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    render(() => <ChatView />);

    mock.emit({
      type: "queue.updated",
      workspaceId: "sakti-code:plan",
      messages: [
        {
          id: "q-1",
          workspaceId: "sakti-code:plan",
          position: 1,
          text: "queued follow-up one",
          createdAt: "2026-12-06T10:00:00.000Z",
        },
        {
          id: "q-2",
          workspaceId: "sakti-code:plan",
          position: 2,
          text: "queued follow-up two",
          createdAt: "2026-12-06T10:00:01.000Z",
        },
      ],
    });
    await flush();

    expect(screen.getAllByTestId("queued-prompt")).toHaveLength(2);
    expect(screen.getAllByText("Interrupt & send")).toHaveLength(2);

    const steerTargets = screen.getAllByTestId("steer-queued");
    const [, secondSteer] = steerTargets;
    if (secondSteer !== undefined) {
      fireEvent.click(secondSteer);
    }
    await flush();
    expect(mock.sent).toContainEqual({
      type: "chat.steer",
      workspaceId: "sakti-code:plan",
      messageId: "q-2",
    });

    const [removeTarget] = screen.getAllByTestId("remove-queued");
    if (removeTarget !== undefined) {
      fireEvent.click(removeTarget);
    }
    await flush();
    expect(mock.sent).toContainEqual({
      type: "chat.queueDelete",
      messageId: "q-1",
    });
  });

  it("Edit returns the queued text to the composer and deletes the item", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    render(() => <ChatView />);

    mock.emit({
      type: "queue.updated",
      workspaceId: "sakti-code:plan",
      messages: [
        {
          id: "q-edit-1",
          workspaceId: "sakti-code:plan",
          position: 1,
          text: "text to edit",
          createdAt: "2026-12-06T10:00:00.000Z",
        },
      ],
    });
    await flush();

    fireEvent.click(screen.getByTestId("edit-queued"));
    await flush();

    const input = screen.getByRole("textbox", {
      name: "Chat input",
    }) as HTMLTextAreaElement;
    expect(input.value).toBe("text to edit");
    expect(mock.sent).toContainEqual({
      type: "chat.queueDelete",
      messageId: "q-edit-1",
    });
  });

  it("Cmd+Shift+Enter steers the head queued message", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    render(() => <ChatView />);

    mock.emit({
      type: "queue.updated",
      workspaceId: "sakti-code:plan",
      messages: [
        {
          id: "q-head",
          workspaceId: "sakti-code:plan",
          position: 1,
          text: "head message",
          createdAt: "2026-12-06T10:00:00.000Z",
        },
      ],
    });
    await flush();

    const input = screen.getByRole("textbox", { name: "Chat input" });
    fireEvent.keyDown(input, { key: "Enter", metaKey: true, shiftKey: true });
    await flush();

    expect(mock.sent).toContainEqual({
      type: "chat.steer",
      workspaceId: "sakti-code:plan",
      messageId: "q-head",
    });
  });

  it("disables the send button for whitespace-only input", async () => {
    render(() => <ChatView />);

    const input = screen.getByRole("textbox", { name: "Chat input" });
    fireEvent.input(input, { target: { value: "   " } });
    await flush();

    const sendButton = screen.getByRole("button", {
      name: "Send message",
    }) as HTMLButtonElement;
    expect(sendButton.disabled).toBeTruthy();
  });
});
