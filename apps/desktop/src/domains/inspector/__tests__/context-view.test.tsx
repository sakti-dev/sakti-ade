import type { ServerEvent, WorkspaceRowDto } from "@sakti-code/server";
import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  connectChatRuntime,
  resetChat,
} from "~/domains/chat/stores/chat-store";
import { setActiveProjectId } from "~/domains/project/stores/project-store";
import { resetTabs, tabs } from "~/domains/tabs/stores/tabs-store";
import {
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";
import type { WsClient } from "~/shared/lib/ws-client";

import { ContextView } from "../components/context-view";
import {
  connectContextRefresh,
  disconnectContextRefresh,
  resetContextState,
} from "../stores/inspector-store";
import {
  CONTEXT_WORKSPACE_ID,
  fixtureContext,
  fixtureEmptyUsage,
} from "./workspace-context-fixture";

const fetchContextMock = vi.hoisted(() => vi.fn());

vi.mock("~/shared/lib/server-api", async (importOriginal) => {
  const actual =
    await importOriginal<typeof import("~/shared/lib/server-api")>();
  return {
    ...actual,
    fetchWorkspaceContext: (...args: unknown[]) => fetchContextMock(...args),
  };
});

const createMockWsClient = () => {
  const listeners = new Set<(event: ServerEvent) => void>();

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
    send: () => true,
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
  };
};

const planRow: WorkspaceRowDto = {
  baseBranch: null,
  branch: null,
  goal: null,
  id: CONTEXT_WORKSPACE_ID,
  kind: "plan",
  name: "Plan",
  overridesProfile: false,
  pendingApproval: null,
  phase: "done",
  projectId: "sakti-code",
  reviewRound: 0,
  specSummary: null,
  status: "todo",
  worktreePath: "/tmp/sakti",
};

describe("ContextView (Standard Memory)", () => {
  beforeEach(() => {
    fetchContextMock.mockReset();
    fetchContextMock.mockResolvedValue(fixtureContext());
    resetChat();
    resetContextState();
    resetTabs();
    setProjectWorkspaces("sakti-code", [planRow]);
    setActiveProjectId("sakti-code");
    setActiveWorkspaceId(CONTEXT_WORKSPACE_ID);
    flush();
  });

  afterEach(() => {
    disconnectContextRefresh();
    resetContextState();
    resetChat();
    resetTabs();
    flush();
  });

  it("reads the workspace context over HTTP and renders real System and History entries", async () => {
    render(() => <ContextView />);

    await waitFor(() => {
      expect(fetchContextMock).toHaveBeenCalledWith(CONTEXT_WORKSPACE_ID);
    });
    await waitFor(() => {
      expect(screen.getByText("AGENTS.md")).toBeTruthy();
    });

    expect(screen.getByLabelText("Standard Memory")).toBeTruthy();
    expect(screen.getByText("Plan role brief")).toBeTruthy();
    expect(screen.getByText("/compact")).toBeTruthy();
    expect(screen.getByText("USER")).toBeTruthy();
    expect(screen.getByText("ASSISTANT")).toBeTruthy();
    expect(screen.getByText("TOOL · edit")).toBeTruthy();
    expect(screen.getByText("COMPACTION")).toBeTruthy();

    // Counts come from the payload, never from hardcoded placeholder numbers.
    expect(screen.getByText(/3 items · 12k chars/u)).toBeTruthy();
    expect(screen.getByText(/4 entries · 6.4k chars/u)).toBeTruthy();
  });

  it("shows the live ACP window and marks the segmented bar as an estimate", async () => {
    render(() => <ContextView />);

    await waitFor(() => {
      expect(screen.getByText("4.6% used")).toBeTruthy();
    });
    expect(screen.getByText("18.4k / 400k")).toBeTruthy();
    expect(screen.getByRole("img", { name: "Estimated context breakdown" }));
    expect(screen.getByText("System 12k")).toBeTruthy();
    expect(screen.getByText("User 4k")).toBeTruthy();
    expect(screen.getByText("Assistant / Tools 2.4k")).toBeTruthy();
    expect(screen.getByText("estimated breakdown")).toBeTruthy();
  });

  it("says No usage reported yet before the first usage_update", async () => {
    fetchContextMock.mockResolvedValue(fixtureEmptyUsage());

    render(() => <ContextView />);

    await waitFor(() => {
      expect(screen.getByText("No usage reported yet")).toBeTruthy();
    });
    expect(screen.queryByText("estimated breakdown")).toBeNull();
    expect(
      screen.getByText(
        "No turns yet. History is read from SQLite, not placeholders."
      )
    ).toBeTruthy();
  });

  it("keeps — / size when ACP reports a window without a used count", async () => {
    fetchContextMock.mockResolvedValue(
      fixtureContext({
        usage: {
          estimated: true,
          segments: [],
          size: 400_000,
          used: null,
        },
      })
    );

    render(() => <ContextView />);

    await waitFor(() => {
      expect(screen.getByText("— / 400k")).toBeTruthy();
    });
    expect(screen.queryByText(/% used/u)).toBeNull();
  });

  it("stays live while streaming through coalesced workspace.usage frames", async () => {
    const mock = createMockWsClient();
    connectChatRuntime(mock.client, "http://127.0.0.1:4000", "test-token");
    connectContextRefresh(mock.client);

    render(() => <ContextView />);

    await waitFor(() => {
      expect(screen.getByText("18.4k / 400k")).toBeTruthy();
    });

    mock.emit({
      type: "workspace.usage",
      workspaceId: CONTEXT_WORKSPACE_ID,
      used: 120_000,
      size: 400_000,
    });
    await flush();

    // The card follows the live frame; the fetched payload only fills gaps.
    expect(screen.getByText("30.0% used")).toBeTruthy();
    expect(screen.getByText("120k / 400k")).toBeTruthy();
    await waitFor(() => {
      expect(fetchContextMock.mock.calls.length).toBeGreaterThan(1);
    });
  });

  it("re-reads history after a turn ends", async () => {
    const mock = createMockWsClient();
    connectContextRefresh(mock.client);

    render(() => <ContextView />);
    await waitFor(() => {
      expect(fetchContextMock).toHaveBeenCalledTimes(1);
    });

    fetchContextMock.mockResolvedValue(
      fixtureContext({
        history: [
          ...fixtureContext().history,
          {
            chars: 30,
            id: "turn-3:user",
            label: "USER",
            payload: "next task",
            payloadKind: "text",
            preview: "next task",
            role: "user",
            status: "completed",
            turnId: "turn-3",
            turnSeq: 3,
          },
        ],
        historyChars: 6450,
      })
    );
    mock.emit({
      type: "turn.end",
      workspaceId: CONTEXT_WORKSPACE_ID,
      turnId: "turn-3",
      seq: 3,
      status: "completed",
    });

    await waitFor(() => {
      expect(screen.getByText("next task")).toBeTruthy();
    });
    expect(screen.getByText(/5 entries · 6.5k chars/u)).toBeTruthy();
  });

  it("expands a discovered file with its body and opens it as a File tab", async () => {
    render(() => <ContextView />);
    await waitFor(() => {
      expect(screen.getByText("AGENTS.md")).toBeTruthy();
    });

    const head = screen.getByRole("button", { name: /AGENTS\.md/u });
    expect(head.getAttribute("aria-expanded")).toBe("false");
    await fireEvent.click(head);
    expect(head.getAttribute("aria-expanded")).toBe("true");
    expect(
      screen.getByText(/# Agent Instructions Read PRODUCT\.md/u)
    ).toBeTruthy();

    await fireEvent.click(
      screen.getByRole("button", { name: "Open AGENTS.md" })
    );
    flush();
    expect(tabs().some((tab) => tab.id === "file:AGENTS.md")).toBe(true);
  });

  it("only offers Open for file-backed System items", async () => {
    render(() => <ContextView />);
    await waitFor(() => {
      expect(screen.getByText("Plan role brief")).toBeTruthy();
    });

    await fireEvent.click(
      screen.getByRole("button", { name: /Plan role brief/u })
    );
    expect(screen.queryByRole("button", { name: /^Open /u })).toBeNull();
    expect(screen.getByText(/Role: Plan/u)).toBeTruthy();
  });

  it("expands a History entry into its canonical SQLite payload", async () => {
    render(() => <ContextView />);
    await waitFor(() => {
      expect(screen.getByText("USER")).toBeTruthy();
    });

    const toolHead = screen.getByRole("button", { name: /TOOL · edit/u });
    await fireEvent.click(toolHead);

    expect(
      screen.getByText('{"kind":"tool_call","title":"edit session.ts"}', {
        exact: true,
      })
    ).toBeTruthy();
    expect(screen.getByText(/settled · turn 1 · json/u)).toBeTruthy();
  });

  it("reports an unavailable server instead of inventing context", async () => {
    fetchContextMock.mockResolvedValue(null);

    render(() => <ContextView />);

    await waitFor(() => {
      expect(screen.getByText("Context is unavailable.")).toBeTruthy();
    });
    expect(screen.queryByText("USER")).toBeNull();
  });
});
