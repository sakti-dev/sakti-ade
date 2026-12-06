import type { ServerEvent } from "@sakti-code/server";
import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  refreshHarnessCatalog,
  refreshProfiles,
} from "~/domains/settings/stores/profiles-store";
import { setServerApiConfig } from "~/shared/lib/server-api";
import type { WsClient } from "~/shared/lib/ws-client";

import { ChatView } from "../components/chat-view";
import {
  connectChatRuntime,
  overridesProfile,
  resetChat,
} from "../stores/chat-store";
import { resetNotificationQueues } from "../stores/notification-queue-store";
import { seedActiveChatScope } from "./seed-active-scope";

Object.defineProperty(HTMLElement.prototype, "clientHeight", {
  configurable: true,
  value: 600,
});

const SCOPE = "sakti-code:plan";

const PROFILES = {
  activeProfileId: "balanced",
  profiles: [
    {
      createdAt: "2026-01-01T00:00:00.000Z",
      id: "balanced",
      isBuiltin: true,
      name: "Balanced",
      roles: {
        build: { harnessId: "vibe-acp", modelId: null, thinkingLevel: null },
        plan: { harnessId: "vibe-acp", modelId: null, thinkingLevel: null },
        review: { harnessId: "vibe-acp", modelId: null, thinkingLevel: null },
        specify: null,
      },
      updatedAt: "2026-01-01T00:00:00.000Z",
    },
    {
      createdAt: "2026-01-01T00:00:00.000Z",
      id: "deep",
      isBuiltin: true,
      name: "Deep",
      roles: {
        build: { harnessId: "vibe-acp", modelId: null, thinkingLevel: null },
        plan: { harnessId: "vibe-acp", modelId: null, thinkingLevel: null },
        review: {
          harnessId: "antigravity",
          modelId: null,
          thinkingLevel: null,
        },
        specify: null,
      },
      updatedAt: "2026-01-01T00:00:00.000Z",
    },
  ],
};

const HARNESSES = [
  {
    available: true,
    binaryPath: "/home/dev/.local/bin/vibe-acp",
    binaryPathOverride: null,
    command: "vibe-acp",
    configOptions: [],
    id: "vibe-acp",
    label: "Mistral Vibe",
    promptSteers: false,
    signInRequired: false,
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
  overrides: boolean
): Extract<ServerEvent, { type: "workspace.config" }> => ({
  type: "workspace.config",
  workspaceId: SCOPE,
  configOptions: [],
  harnessId: "vibe-acp",
  overridesProfile: overrides,
  promptSteers: false,
  selected: { modelId: "mistral-large" },
});

describe("composer Profile chip", () => {
  const originalFetch = globalThis.fetch;
  let calls: string[];

  beforeEach(async () => {
    calls = [];
    resetChat();
    resetNotificationQueues();
    seedActiveChatScope();
    globalThis.fetch = vi.fn(
      async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        calls.push(`${init?.method ?? "GET"} ${new URL(url).pathname}`);
        if (url.includes("/settings/profiles")) {
          return new Response(JSON.stringify(PROFILES), { status: 200 });
        }
        if (url.includes("/settings/active-profile")) {
          return new Response(
            JSON.stringify({ ...PROFILES, activeProfileId: "deep" }),
            { status: 200 }
          );
        }
        return new Response(JSON.stringify({ harnesses: HARNESSES }), {
          status: 200,
        });
      }
    ) as unknown as typeof fetch;
    setServerApiConfig({ baseUrl: "http://127.0.0.1:4000", token: "tok" });
    await refreshProfiles();
    await refreshHarnessCatalog();
    flush();
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
    setServerApiConfig(null);
  });

  it("shows the active Profile beside Harness · Model · Thinking", async () => {
    render(() => <ChatView />);

    const chip = screen.getByRole("button", { name: "Select profile" });
    expect(chip.textContent).toContain("Balanced");
    expect(chip.getAttribute("data-profile-id")).toBe("balanced");
    expect(screen.getByRole("button", { name: "Select harness" })).toBeTruthy();
  });

  it("switches the active Profile from the pill", async () => {
    render(() => <ChatView />);

    await fireEvent.click(
      screen.getByRole("button", { name: "Select profile" })
    );
    await flush();
    await fireEvent.click(screen.getByTestId("profile-option-deep"));

    await waitFor(() => {
      expect(calls).toContain("POST /settings/active-profile");
    });
    await waitFor(() => {
      expect(
        screen
          .getByRole("button", { name: "Select profile" })
          .getAttribute("data-profile-id")
      ).toBe("deep");
    });
  });

  it("offers Reset to Profile default only while the workspace overrides", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "tok");
    mock.emit(configEvent(false));
    await flush();

    render(() => <ChatView />);
    expect(screen.queryByTestId("reset-to-profile")).toBeNull();

    mock.emit(configEvent(true));
    await flush();
    expect(overridesProfile()).toBe(true);

    const reset = await screen.findByTestId("reset-to-profile");
    await fireEvent.click(reset);
    expect(mock.sent).toContainEqual({
      type: "workspace.resetToProfile",
      workspaceId: SCOPE,
    });
  });
});
