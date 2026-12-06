import type { ConfigOptionDto, ServerEvent } from "@sakti-code/server";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import type { WsClient } from "~/shared/lib/ws-client";

import { ChatView } from "../components/chat-view";
import {
  activeSessionStore,
  connectChatRuntime,
  permissionMode,
  resetChat,
  sendMessage,
  setPermissionMode,
  switchWorkspace,
  workspaceConfig,
  workspaceUsage,
} from "../stores/chat-store";
import { resetNotificationQueues } from "../stores/notification-queue-store";
import { seedActiveChatScope } from "./seed-active-scope";

Object.defineProperty(HTMLElement.prototype, "clientHeight", {
  configurable: true,
  value: 600,
});

const SCOPE = "sakti-code:plan";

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

const modelOption = (
  overrides: Partial<ConfigOptionDto> = {}
): ConfigOptionDto => ({
  id: "model",
  name: "Model",
  currentValue: "mistral-large",
  options: [
    {
      value: "mistral-large",
      name: "Mistral Large",
      meta: { thinkingLevels: ["low", "high"] },
    },
    { value: "mistral-small", name: "Mistral Small" },
  ],
  ...overrides,
});

const thinkingOption = (): ConfigOptionDto => ({
  id: "thinking",
  name: "Thinking",
  currentValue: "medium",
  options: [
    { value: "low", name: "Low" },
    { value: "medium", name: "Medium" },
    { value: "high", name: "High" },
  ],
});

const modeOption = (): ConfigOptionDto => ({
  id: "mode",
  name: "Permission mode",
  currentValue: "ask",
  options: [
    { value: "ask", name: "Ask" },
    { value: "accept_edits", name: "Accept edits" },
    { value: "full_access", name: "Full access" },
  ],
});

const configEvent = (
  configOptions: readonly ConfigOptionDto[],
  selected: Record<string, string>
): Extract<ServerEvent, { type: "workspace.config" }> => ({
  type: "workspace.config",
  workspaceId: SCOPE,
  configOptions,
  harnessId: "vibe-acp",
  overridesProfile: false,
  promptSteers: false,
  selected,
});

const emitLiveConfig = (mock: ReturnType<typeof createMockWsClient>): void => {
  mock.emit(
    configEvent([modelOption(), thinkingOption(), modeOption()], {
      modelId: "mistral-large",
      thinkingLevel: "medium",
      mode: "ask",
    })
  );
};

const openComposer = async () => {
  render(() => <ChatView />);
  await flush();
};

const selectorButton = (name: string): HTMLButtonElement =>
  screen.getByRole("button", { name }) as HTMLButtonElement;

describe("live composer config selectors, usage, and compact dividers", () => {
  beforeEach(() => {
    resetChat();
    resetNotificationQueues();
    setPermissionMode("ask");
    if (typeof localStorage !== "undefined") {
      localStorage.clear();
    }
    seedActiveChatScope();
  });

  it("shows graceful placeholders until a session publishes configOptions", async () => {
    await openComposer();

    const model = selectorButton("Select model");
    expect(model.disabled).toBeTruthy();
    expect(model.textContent).toContain("Model");

    const thinking = selectorButton("Select thinking");
    expect(thinking.disabled).toBeTruthy();
    expect(thinking.textContent).toContain("Thinking");
  });

  it("renders live Model and Thinking selections and writes changes via workspace.setConfig", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    await openComposer();

    emitLiveConfig(mock);
    await flush();

    expect(selectorButton("Select model").textContent).toContain(
      "Mistral Large"
    );
    expect(selectorButton("Select thinking").textContent).toContain("Medium");

    fireEvent.click(selectorButton("Select model"));
    await flush();
    fireEvent.click(selectorButton("Mistral Small"));
    await flush();
    expect(mock.sent).toContainEqual({
      type: "workspace.setConfig",
      workspaceId: SCOPE,
      configId: "model",
      value: "mistral-small",
    });

    fireEvent.click(selectorButton("Select thinking"));
    await flush();
    fireEvent.click(selectorButton("High"));
    await flush();
    expect(mock.sent).toContainEqual({
      type: "workspace.setConfig",
      workspaceId: SCOPE,
      configId: "thinking",
      value: "high",
    });
  });

  it("filters Thinking choices by the selected model's _meta.thinking_levels", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    await openComposer();

    emitLiveConfig(mock);
    await flush();

    fireEvent.click(selectorButton("Select thinking"));
    await flush();

    // "Mistral Large" only allows low/high, so Medium is filtered out.
    expect(selectorButton("Low")).toBeTruthy();
    expect(selectorButton("High")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Medium" })).toBeNull();
  });

  it("syncs PermissionSelector changes to the ACP mode option alongside client state", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    await openComposer();

    emitLiveConfig(mock);
    await flush();

    fireEvent.click(selectorButton("Permission mode"));
    await flush();
    fireEvent.click(selectorButton("Accept edits"));
    await flush();

    expect(permissionMode()).toBe("accept_edits");
    expect(mock.sent).toContainEqual({
      type: "workspace.setConfig",
      workspaceId: SCOPE,
      configId: "mode",
      value: "accept_edits",
    });
  });

  it("does not send workspace.setConfig for mode when the harness offers none", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    await openComposer();

    mock.emit(
      configEvent([modelOption(), thinkingOption()], {
        modelId: "mistral-large",
        thinkingLevel: "medium",
      })
    );
    await flush();

    fireEvent.click(selectorButton("Permission mode"));
    await flush();
    fireEvent.click(selectorButton("Full access"));
    await flush();

    expect(permissionMode()).toBe("full_access");
    expect(mock.sent).not.toContainEqual(
      expect.objectContaining({ configId: "mode" })
    );
  });

  it("stores coalesced workspace.usage per workspace for the Context panel", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    await flush();

    mock.emit({
      type: "workspace.usage",
      workspaceId: SCOPE,
      used: 500,
      size: 8000,
    });
    mock.emit({
      type: "workspace.usage",
      workspaceId: "other-ws",
      used: 999,
      size: 1000,
    });
    await flush();
    expect(workspaceUsage()).toEqual({ used: 500, size: 8000 });

    mock.emit({
      type: "workspace.usage",
      workspaceId: SCOPE,
      used: null,
      size: 8000,
    });
    await flush();
    expect(workspaceUsage()).toEqual({ used: null, size: 8000 });
  });

  it("renders /compact notice blocks as a divider that survives turn end", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    await openComposer();

    sendMessage("/compact");
    await flush();
    mock.emit({
      seq: 1,
      turnId: "turn-c1",
      type: "turn.ack",
      userBlockId: "u-c1",
      workspaceId: SCOPE,
    });
    await flush();
    mock.emit({
      blockId: "notice-1",
      payload: {
        kind: "notice",
        tone: "info",
        label: "Context compacted",
      },
      seq: 2,
      settled: true,
      turnId: "turn-c1",
      type: "acp.update",
      workspaceId: SCOPE,
    });
    await flush();

    const divider = screen.getByTestId("timeline-notice");
    expect(divider.textContent).toContain("Context compacted");
    expect(divider.getAttribute("role")).toBe("separator");

    mock.emit({
      seq: 3,
      status: "completed",
      turnId: "turn-c1",
      type: "turn.end",
      workspaceId: SCOPE,
    });
    await flush();

    // The divider stays visible after the turn settles (not collapsed away).
    expect(screen.getByTestId("timeline-notice").textContent).toContain(
      "Context compacted"
    );
    expect(activeSessionStore.store.turns[0]?.summary?.parts).toHaveLength(1);
  });

  it("renders a failure notice with its error detail", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    await openComposer();

    sendMessage("/compact fail");
    await flush();
    mock.emit({
      seq: 1,
      turnId: "turn-c2",
      type: "turn.ack",
      userBlockId: "u-c2",
      workspaceId: SCOPE,
    });
    await flush();
    mock.emit({
      blockId: "notice-2",
      payload: {
        kind: "notice",
        tone: "error",
        label: "Context compaction failed",
        detail: "compaction failed: provider error",
      },
      seq: 2,
      settled: true,
      turnId: "turn-c2",
      type: "acp.update",
      workspaceId: SCOPE,
    });
    mock.emit({
      seq: 3,
      status: "error",
      turnId: "turn-c2",
      type: "turn.end",
      workspaceId: SCOPE,
    });
    await flush();

    const divider = screen.getByTestId("timeline-notice");
    expect(divider.textContent).toContain("Context compaction failed");
    expect(divider.textContent).toContain("compaction failed: provider error");
  });

  it("reloads persisted notice blocks from turn history into the timeline", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    const fetchMock = vi.fn(async () => ({
      json: async () => ({
        nextBeforeSeq: null,
        turns: [
          {
            blocks: [
              {
                id: "ub-1",
                kind: "text",
                payload: { kind: "text", text: "/compact" },
                seq: 1,
                status: "settled",
              },
              {
                id: "nb-1",
                kind: "notice",
                payload: {
                  kind: "notice",
                  label: "Context compacted",
                  tone: "info",
                },
                seq: 2,
                status: "settled",
              },
            ],
            completedAt: "2026-12-06T10:00:05.000Z",
            createdAt: "2026-12-06T10:00:00.000Z",
            id: "turn-db-1",
            seq: 1,
            status: "completed",
            userText: "/compact",
          },
        ],
      }),
      ok: true,
      status: 200,
    }));
    vi.stubGlobal("fetch", fetchMock);

    await openComposer();
    await switchWorkspace(SCOPE);
    await flush();

    const divider = screen.getByTestId("timeline-notice");
    expect(divider.textContent).toContain("Context compacted");

    vi.unstubAllGlobals();
  });

  it("exposes the live config state per workspace in the store", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    await flush();

    expect(workspaceConfig()).toBeUndefined();
    emitLiveConfig(mock);
    await flush();

    expect(workspaceConfig()?.selected).toEqual({
      modelId: "mistral-large",
      thinkingLevel: "medium",
      mode: "ask",
    });
    expect(workspaceConfig()?.configOptions.map((o) => o.id)).toEqual([
      "model",
      "thinking",
      "mode",
    ]);

    // Another workspace's config never leaks into the active scope.
    mock.emit({
      type: "workspace.config",
      workspaceId: "other-ws",
      configOptions: [],
      harnessId: "antigravity",
      overridesProfile: false,
      promptSteers: true,
      selected: {},
    });
    await flush();
    expect(workspaceConfig()?.configOptions).toHaveLength(3);
  });
});
