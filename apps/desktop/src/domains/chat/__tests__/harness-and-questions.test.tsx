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
    globalThis.fetch = vi.fn(
      async () =>
        new Response(JSON.stringify({ harnesses: HARNESS_CATALOG }), {
          status: 200,
        })
    ) as unknown as typeof fetch;
    setServerApiConfig({ baseUrl: "http://127.0.0.1:4000", token: "tok" });
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
    setServerApiConfig(null);
  });

  it("loads the harness catalog and shows the active harness chip", async () => {
    await refreshHarnesses();
    await flush();
    expect(harnesses().map((entry) => entry.id)).toStrictEqual([
      "vibe-acp",
      "antigravity",
    ]);
    expect(workspaceHarnessId()).toBe("vibe-acp");
    expect(promptSteers()).toBe(false);

    render(() => <ChatView />);
    const chip = screen.getByRole("button", { name: "Select harness" });
    expect(chip.textContent).toContain("Mistral Vibe");
    expect(chip.getAttribute("data-harness-id")).toBe("vibe-acp");
  });

  it("switches harness through workspace.setHarness and flips the streaming agent chip", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    mock.emit(configEvent("antigravity", true));
    await flush();
    expect(workspaceHarnessId()).toBe("antigravity");
    expect(promptSteers()).toBe(true);

    render(() => <ChatView />);
    const chip = screen.getByRole("button", { name: "Select harness" });
    expect(chip.textContent).toContain("Antigravity");

    fireEvent.click(chip);
    await flush();
    fireEvent.click(screen.getByTestId("harness-option-vibe-acp"));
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
    expect(steerButton().getAttribute("data-steer-mode")).toBe("interrupt");

    mock.emit(configEvent("antigravity", true));
    await flush();
    expect(steerButton().textContent).toContain("Steer");
    expect(steerButton().getAttribute("data-steer-mode")).toBe("concurrent");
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

  it("renders an elicitation questionnaire and submits the answers", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    mock.emit(configEvent("antigravity", true));
    render(() => <ChatView />);

    // A question card is never auto-approved, even in full access.
    mock.emit(
      permissionEvent({
        kind: "permission",
        toolCallId: "interaction_ask_1",
        title: "Which database should I use?",
        options: [
          { optionId: "accept", label: "Submit" },
          { optionId: "decline", label: "Decline" },
        ],
        question: {
          message: "Which database should I use?",
          fields: [
            {
              name: "engine",
              label: "Engine",
              type: "choice",
              options: [
                { value: "postgres", label: "postgres" },
                { value: "sqlite", label: "sqlite" },
              ],
            },
            { name: "note", label: "note", type: "text" },
          ],
        },
      })
    );
    await flush();

    const card = screen.getByTestId("question-card");
    expect(card.textContent).toContain("Which database should I use?");
    expect(card.textContent).toContain("Engine");

    const note = screen.getByLabelText("note") as HTMLInputElement;
    fireEvent.input(note, { target: { value: "because" } });
    await flush();
    fireEvent.change(screen.getByLabelText("Engine"), {
      target: { value: "sqlite" },
    });
    await flush();
    fireEvent.click(screen.getByTestId("question-submit"));
    await flush();

    expect(mock.sent).toContainEqual({
      type: "permission.reply",
      permissionId: "perm-1",
      optionId: "accept",
      content: { engine: "sqlite", note: "because" },
    });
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
});
