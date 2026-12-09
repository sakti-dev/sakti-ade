import type { ServerEvent } from "@sakti-code/server";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { setServerApiConfig } from "~/shared/lib/server-api";
import type { WsClient } from "~/shared/lib/ws-client";

import { ChatView } from "../components/chat-view";
import {
  connectChatRuntime,
  harnesses,
  promptSteers,
  refreshHarnesses,
  resetChat,
  sendMessage,
  setWorkspaceHarness,
  signInRequired,
  workspaceHarnessId,
} from "../stores/chat-store";
import { resetNotificationQueues } from "../stores/notification-queue-store";
import { seedActiveChatScope } from "./seed-active-scope";

Object.defineProperty(HTMLElement.prototype, "clientHeight", {
  configurable: true,
  value: 600,
});

const SCOPE = "sakti-code:plan";

const HARNESS_CATALOG = [
  {
    available: true,
    binaryPath: "/home/dev/.local/bin/vibe-acp",
    command: "vibe-acp",
    id: "vibe-acp",
    label: "Mistral Vibe",
    promptSteers: false,
    signInRequired: false,
  },
  {
    available: false,
    binaryPath: null,
    command: "agy acp --disable-telemetry",
    id: "antigravity",
    label: "Antigravity",
    promptSteers: true,
    reason: "Antigravity not signed in — run 'agy --login'",
    signInRequired: true,
  },
];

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

const configEvent = (
  harnessId: string,
  steer: boolean
): Extract<ServerEvent, { type: "workspace.config" }> => ({
  type: "workspace.config",
  workspaceId: SCOPE,
  configOptions: [],
  harnessId,
  overridesProfile: false,
  promptSteers: steer,
  selected: {},
});

const permissionEvent = (
  payload: Extract<
    Extract<ServerEvent, { type: "acp.update" }>["payload"],
    { kind: "permission" }
  >
): Extract<ServerEvent, { type: "acp.update" }> => ({
  type: "acp.update",
  workspaceId: SCOPE,
  turnId: "turn-1",
  seq: 1,
  blockId: "perm-1",
  payload,
  settled: false,
});

const steerButton = (): HTMLElement =>
  screen.getAllByTestId("steer-queued")[0] as HTMLElement;

describe("harness selector and antigravity interactions", () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    resetChat();
    resetNotificationQueues();
    seedActiveChatScope();
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      // A fully onboarded project keeps the docked OnboardingCard out of
      // these chat assertions.
      if (url.includes("/onboarding")) {
        return new Response(
          JSON.stringify({
            hasAgentsMd: true,
            hasAgentsScripts: true,
            hasGitCommit: true,
            scripts: [],
          }),
          { status: 200 }
        );
      }
      return new Response(JSON.stringify({ harnesses: HARNESS_CATALOG }), {
        status: 200,
      });
    }) as unknown as typeof fetch;
    setServerApiConfig({ baseUrl: "http://127.0.0.1:4000", token: "tok" });
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
    setServerApiConfig(null);
  });

  it("loads the harness catalog and shows the active harness status", async () => {
    await refreshHarnesses();
    await flush();
    expect(harnesses().map((entry) => entry.id)).toStrictEqual([
      "vibe-acp",
      "antigravity",
    ]);
    expect(workspaceHarnessId()).toBe("vibe-acp");
    expect(promptSteers()).toBe(false);

    render(() => <ChatView />);
    const status = screen.getByTestId("active-agent-status");
    expect(status.textContent).toContain("Mistral Vibe");
  });

  it("switches harness through workspace.setHarness and updates the status pill", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    mock.emit(configEvent("antigravity", true));
    await flush();
    expect(workspaceHarnessId()).toBe("antigravity");
    expect(promptSteers()).toBe(true);

    render(() => <ChatView />);
    const status = screen.getByTestId("active-agent-status");
    expect(status.textContent).toContain("Antigravity");

    setWorkspaceHarness("vibe-acp");
    await flush();

    expect(mock.sent).toContainEqual({
      type: "workspace.setHarness",
      workspaceId: SCOPE,
      harnessId: "vibe-acp",
    });
  });

  it("labels the queued prompt action Steer on promptSteers harnesses only", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");

    mock.emit(configEvent("vibe-acp", false));
    mock.emit({
      type: "queue.updated",
      workspaceId: SCOPE,
      messages: [
        {
          id: "q-1",
          workspaceId: SCOPE,
          position: 0,
          text: "queued follow-up",
          createdAt: "2026-01-01T00:00:00.000Z",
        },
      ],
    });
    await flush();
    render(() => <ChatView />);
    expect(steerButton().textContent).toContain("Interrupt & send");
    expect(steerButton().dataset.steerMode).toBe("interrupt");

    mock.emit(configEvent("antigravity", true));
    await flush();
    expect(steerButton().textContent).toContain("Steer");
    expect(steerButton().dataset.steerMode).toBe("concurrent");
    expect(steerButton().getAttribute("title")).toBe(
      "Steer (concurrent prompt)"
    );
  });

  it("renders the agy security warning on a permission card", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    mock.emit(configEvent("antigravity", true));
    render(() => <ChatView />);

    mock.emit(
      permissionEvent({
        kind: "permission",
        toolCallId: "tool-warn-1",
        title: "Delete build output",
        options: [
          { optionId: "allow_once", label: "Allow once" },
          { optionId: "reject_once", label: "Reject once" },
        ],
        warning: "Removing files inside the repo.",
      })
    );
    await flush();

    expect(screen.getByTestId("permission-warning").textContent).toContain(
      "Removing files inside the repo."
    );
  });

  it("surfaces the actionable agy --login banner on an auth error", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    mock.emit(configEvent("antigravity", true));
    render(() => <ChatView />);

    mock.emit({
      type: "server.error",
      workspaceId: SCOPE,
      message: "Antigravity not signed in — run 'agy --login'",
    });
    await flush();

    expect(signInRequired()).toBe(true);
    const banner = screen.getByTestId("sign-in-banner");
    expect(banner.textContent).toContain("Sign in with agy --login");

    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    await flush();
    expect(signInRequired()).toBe(false);
    expect(screen.queryByTestId("sign-in-banner")).toBeNull();
  });

  it("renders a deferred 'Switched from X to Y' notice above the new turn instead of below it", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    mock.emit(configEvent("vibe-acp", false));
    render(() => <ChatView />);

    sendMessage("first-question-token");
    mock.emit({
      type: "turn.ack",
      workspaceId: SCOPE,
      turnId: "t-1",
      seq: 1,
      userBlockId: "u-1",
    });
    mock.emit({
      type: "acp.update",
      workspaceId: SCOPE,
      turnId: "t-1",
      seq: 2,
      blockId: "b-asst-1",
      settled: true,
      payload: {
        kind: "text",
        text: "first-reply-token",
      },
    });
    mock.emit({
      type: "turn.end",
      workspaceId: SCOPE,
      turnId: "t-1",
      seq: 3,
      status: "completed",
    });
    await flush();

    // Switch harness and start turn t-2: the server emits the handoff divider
    // with `beforeTurnId: "t-2"` right after `t-2` starts.
    mock.emit(configEvent("antigravity", true));
    sendMessage("second-question-token");
    mock.emit({
      type: "turn.ack",
      workspaceId: SCOPE,
      turnId: "t-2",
      seq: 3,
      userBlockId: "u-2",
    });
    mock.emit({
      type: "acp.update",
      workspaceId: SCOPE,
      turnId: "notice-t-2",
      beforeTurnId: "t-2",
      seq: 4,
      blockId: "b-notice-1",
      settled: true,
      payload: {
        kind: "notice",
        tone: "info",
        label: "Switched from Mistral Vibe to Antigravity",
      },
    });
    mock.emit({
      type: "acp.update",
      workspaceId: SCOPE,
      turnId: "t-2",
      seq: 5,
      blockId: "b-asst-2",
      settled: true,
      payload: {
        kind: "text",
        text: "second-reply-token",
      },
    });
    mock.emit({
      type: "turn.end",
      workspaceId: SCOPE,
      turnId: "t-2",
      seq: 6,
      status: "completed",
    });
    await flush();

    const firstReply = screen.getByText("first-reply-token");
    const divider = screen.getByTestId("timeline-notice");
    const secondQuestion = screen.getByText("second-question-token");
    const secondReply = screen.getByText("second-reply-token");
    expect(divider.textContent).toContain(
      "Switched from Mistral Vibe to Antigravity"
    );
    expect(
      Boolean(
        firstReply.compareDocumentPosition(divider) &
        Node.DOCUMENT_POSITION_FOLLOWING
      )
    ).toBe(true);
    expect(
      Boolean(
        divider.compareDocumentPosition(secondQuestion) &
        Node.DOCUMENT_POSITION_FOLLOWING
      )
    ).toBe(true);
    expect(
      Boolean(
        secondQuestion.compareDocumentPosition(secondReply) &
        Node.DOCUMENT_POSITION_FOLLOWING
      )
    ).toBe(true);
    // Notice-only divider turns must not render a PartFooter timestamp row.
    const dividerTurnRoot = divider.closest("[data-component='session-turn']");
    expect(dividerTurnRoot?.querySelector("[data-slot='part-footer']")).toBeNull();
  });

  it("does not duplicate optimistic user turn when a pre-turn gate notice arrives before turn.ack", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    mock.emit(configEvent("vibe-acp", false));
    render(() => <ChatView />);

    sendMessage("hi");
    // Server emits Build Gate Dismissed (no beforeTurnId) before turn.ack.
    mock.emit({
      type: "acp.update",
      workspaceId: SCOPE,
      turnId: "gate-turn-1",
      seq: 1,
      blockId: "b-gate-1",
      settled: true,
      payload: {
        kind: "notice",
        tone: "info",
        label: "Build Gate Dismissed",
        gate: { kind: "build", outcome: "dismissed" },
      },
    });
    mock.emit({
      type: "turn.ack",
      workspaceId: SCOPE,
      turnId: "t-hi",
      seq: 2,
      userBlockId: "u-hi",
      userText: "hi",
    });
    mock.emit({
      type: "acp.update",
      workspaceId: SCOPE,
      turnId: "notice-switch-1",
      beforeTurnId: "t-hi",
      seq: 3,
      blockId: "b-switch-1",
      settled: true,
      payload: {
        kind: "notice",
        tone: "info",
        label: "Switched from Antigravity to Mistral Vibe",
      },
    });
    mock.emit({
      type: "acp.update",
      workspaceId: SCOPE,
      turnId: "t-hi",
      seq: 4,
      blockId: "b-asst-hi",
      settled: true,
      payload: {
        kind: "text",
        text: "Hello!",
      },
    });
    mock.emit({
      type: "turn.end",
      workspaceId: SCOPE,
      turnId: "t-hi",
      seq: 5,
      status: "completed",
    });
    await flush();

    expect(screen.getAllByText("hi")).toHaveLength(1);
    expect(screen.queryByText(/Working for/u)).toBeNull();
    expect(screen.getByTestId("timeline-settled-gate").textContent).toContain(
      "Build Gate Dismissed"
    );
    expect(screen.getByTestId("timeline-notice").textContent).toContain(
      "Switched from Antigravity to Mistral Vibe"
    );
  });
});
