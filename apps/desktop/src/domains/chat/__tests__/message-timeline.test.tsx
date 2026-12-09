import type { WorkspaceRowDto } from "@sakti-code/server";
import { render } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";

import "../components/parts/register-parts";
import {
  resetWorkspaces,
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";

import { MessageTimeline } from "../components/message-timeline";
import { createSessionStore } from "../stores/session-store";
import type { UIMessage } from "../types";

const fetchWorkspaceBranchesMock = vi.hoisted(() => vi.fn());

vi.mock(import("~/shared/lib/server-api"), () => ({
  fetchWorkspaceBranches: (...args: unknown[]) =>
    fetchWorkspaceBranchesMock(...args),
}));

beforeEach(() => {
  fetchWorkspaceBranchesMock.mockReset();
  fetchWorkspaceBranchesMock.mockResolvedValue({ branches: [] });
  resetWorkspaces();
});

// Ensure ResizeObserver and clientHeight are available in jsdom
if (globalThis.ResizeObserver === undefined) {
  globalThis.ResizeObserver = class ResizeObserver {
    observe = vi.fn();
    unobserve = vi.fn();
    disconnect = vi.fn();
  };
}

Object.defineProperty(HTMLElement.prototype, "clientHeight", {
  configurable: true,
  value: 600,
});

const makeUserMessage = (id: string, content: string): UIMessage => ({
  content,
  id,
  isStreaming: false,
  parts: [{ type: "text", text: content }],
  role: "user",
  timestamp: 1000,
});

const makeAssistantMessage = (id: string, isStreaming = true): UIMessage => ({
  content: "",
  id,
  isStreaming,
  parts: [],
  role: "assistant",
  timestamp: 1001,
});

describe(MessageTimeline, () => {
  it("streams deltas into the active turn and keeps settled turn DOM nodes stable", async () => {
    const { store, actions } = createSessionStore();

    actions.startTurn(makeUserMessage("u1", "First question"));
    actions.addAssistantMessage(makeAssistantMessage("a1", false));
    actions.appendTextToken("a1", "Settled answer");
    actions.finalizeMessage("a1");
    actions.finalizeTurn(1500);
    flush();

    const { container } = render(() => (
      <MessageTimeline sessionId="s1" turns={() => store.turns} />
    ));

    const firstTurnEl =
      container.querySelector('[data-turn-id="u1"]') ??
      container.querySelector("[data-turn-id]");
    expect(firstTurnEl).not.toBeNull();
    expect(container.textContent).toContain("First question");
    expect(container.textContent).toContain("Settled answer");

    // Start a second turn and stream deltas into it
    actions.startTurn(makeUserMessage("u2", "Second question"));
    actions.addAssistantMessage(makeAssistantMessage("a2", true));
    actions.appendTextToken("a2", "Streaming ");
    actions.appendTextToken("a2", "delta");
    flush();

    await Promise.resolve();

    expect(container.textContent).toContain("Second question");
    expect(container.textContent).toContain("Streaming delta");

    // The settled first turn DOM node should be the exact same reference
    const firstTurnElAfter = container.querySelector(
      `[data-turn-id="${store.turns[0]!.id}"]`
    );
    expect(firstTurnElAfter).toBe(firstTurnEl);

    // Its Velomark/Markdown child node should also be the exact same DOM node (0 remounts)
    const firstMarkdownEl = firstTurnEl?.querySelector(
      '[data-component="markdown"]'
    );
    expect(firstMarkdownEl).not.toBeNull();
    expect(firstTurnElAfter?.querySelector('[data-component="markdown"]')).toBe(
      firstMarkdownEl
    );
  });

  it("renders settled gate notices inline in the timeline", () => {
    const { store, actions } = createSessionStore();
    actions.addNoticeTurn({
      detail: "Seq · sakti/timeline-divider",
      gate: {
        branch: "sakti/timeline-divider",
        kind: "build",
        mode: "seq",
        outcome: "approved",
        specTab: "Spec",
      },
      label: "Approved to Build",
      tone: "info",
    });
    flush();

    const { container } = render(() => (
      <MessageTimeline sessionId="s1" turns={() => store.turns} />
    ));

    const gate = container.querySelector(
      '[data-testid="timeline-settled-gate"]'
    );
    expect(gate).not.toBeNull();
    expect(gate?.textContent).toContain("Approved to Build");
    expect(gate?.textContent).toContain("Seq · sakti/timeline-divider");
    expect(gate?.textContent).toContain("Open Spec");
  });
});

const projectId = "sakti-code";
const planId = `${projectId}:plan`;

const planRow = (
  overrides: Partial<WorkspaceRowDto> = {}
): WorkspaceRowDto => ({
  baseBranch: null,
  branch: null,
  goal: null,
  id: planId,
  kind: "plan",
  name: "Plan",
  overridesProfile: false,
  pendingApproval: null,
  phase: "done",
  projectId,
  specSummary: null,
  status: "todo",
  verifyRound: 0,
  worktreePath: "/tmp/sakti",
  ...overrides,
});

const seedPlanProposal = (): void => {
  resetWorkspaces();
  setProjectWorkspaces(projectId, [
    planRow({
      pendingApproval: {
        baseBranch: "main",
        branchPreview: "sakti/timeline-divider",
        goal: "Ship the timeline divider",
        harnessId: null,
        kind: "approve_mission",
        name: "Timeline Divider",
        requestedAt: "2026-01-01T00:00:00.000Z",
      },
    }),
  ]);
  setActiveProjectId(projectId);
  setActiveWorkspaceId(planId);
  flush();
};

const rowIds = (container: HTMLElement): string[] =>
  [...container.querySelectorAll<HTMLElement>("[data-row-id]")].map(
    (el) => el.dataset.rowId ?? ""
  );

describe("MessageTimeline rows", () => {
  it("renders a pending mission proposal as an anchored row split from its turn", () => {
    seedPlanProposal();
    const { store, actions } = createSessionStore();
    const turnId = () => store.turns[0]?.id ?? "";

    actions.startTurn(makeUserMessage("u1", "Ship the timeline divider"));
    // Pre-call text + the create_mission tool call land in intermediates.
    actions.addAssistantMessage(makeAssistantMessage("a1", true));
    actions.appendTextToken("a1", "Inspecting the repo first.");
    actions.addToolCall("a1", "tc1", "mcp_sakti.create_mission", {
      name: "Timeline Divider",
    });
    // Post-call content keeps streaming into the summary.
    actions.addAssistantMessage(makeAssistantMessage("a2", true));
    actions.appendTextToken("a2", "Mission staged, awaiting your approval.");
    flush();

    const { container } = render(() => (
      <MessageTimeline sessionId={planId} turns={() => store.turns} />
    ));

    expect(rowIds(container)).toEqual([
      `${turnId()}#a`,
      "mission-actions",
      `${turnId()}#b`,
    ]);

    // Exactly one card, rendered inside a measured virtual row.
    const cards = container.querySelectorAll('[data-testid="approve-mission"]');
    expect(cards).toHaveLength(1);
    expect(
      (cards[0]?.closest("[data-row-id]") as HTMLElement | null)?.dataset.rowId
    ).toBe("mission-actions");

    // The split: pre-call content (and the user message) above the card,
    // post-call content below it. The gate tool line itself is hidden by
    // design (isHiddenLifecycleTool) — the card represents it.
    const sliceA = container.querySelector(`[data-row-id="${turnId()}#a"]`);
    const sliceB = container.querySelector(`[data-row-id="${turnId()}#b"]`);
    expect(sliceA?.textContent).toContain("Inspecting the repo first.");
    expect(sliceA?.textContent).toContain("Ship the timeline divider");
    expect(sliceB?.textContent).toContain(
      "Mission staged, awaiting your approval."
    );
    expect(sliceA?.textContent).not.toContain(
      "Mission staged, awaiting your approval."
    );
  });

  it("streams continued content into the continuation row below the card", () => {
    seedPlanProposal();
    const { store, actions } = createSessionStore();
    const turnId = () => store.turns[0]?.id ?? "";

    actions.startTurn(makeUserMessage("u1", "Ship the timeline divider"));
    actions.addAssistantMessage(makeAssistantMessage("a1", true));
    actions.appendTextToken("a1", "Inspecting the repo first.");
    actions.addToolCall("a1", "tc1", "mcp_sakti.create_mission", {
      name: "Timeline Divider",
    });
    actions.addAssistantMessage(makeAssistantMessage("a2", true));
    actions.appendTextToken("a2", "Mission staged, awaiting your approval.");
    flush();

    const { container } = render(() => (
      <MessageTimeline sessionId={planId} turns={() => store.turns} />
    ));

    actions.appendTextToken("a2", " It will spin up the worktree.");
    flush();

    const sliceB = container.querySelector(`[data-row-id="${turnId()}#b"]`);
    expect(sliceB?.textContent).toContain("It will spin up the worktree.");
    // New intermediates after the gate also land below the card.
    actions.addAssistantMessage(makeAssistantMessage("a3", true));
    actions.appendTextToken("a3", "Follow-up note.");
    flush();

    const ids = rowIds(container);
    expect(ids.at(-1)).toBe(`${turnId()}#b`);
    const sliceBAfter = container.querySelector(
      `[data-row-id="${turnId()}#b"]`
    );
    expect(sliceBAfter?.textContent).toContain("Follow-up note.");
  });

  it("anchors the card after the last turn when no tool-call anchor is found", () => {
    seedPlanProposal();
    const { store, actions } = createSessionStore();
    const turnId = () => store.turns[0]?.id ?? "";

    actions.startTurn(makeUserMessage("u1", "First question"));
    actions.addAssistantMessage(makeAssistantMessage("a1", false));
    actions.appendTextToken("a1", "Settled answer");
    actions.finalizeMessage("a1");
    actions.finalizeTurn(1500);
    flush();

    const { container } = render(() => (
      <MessageTimeline sessionId={planId} turns={() => store.turns} />
    ));

    expect(rowIds(container)).toEqual([turnId(), "mission-actions"]);
    expect(
      container.querySelector('[data-testid="approve-mission"]')
    ).not.toBeNull();
  });

  it("renders the footer as a measured row and no card without a gate", () => {
    const { store, actions } = createSessionStore();
    const turnId = () => store.turns[0]?.id ?? "";

    actions.startTurn(makeUserMessage("u1", "First question"));
    actions.addAssistantMessage(makeAssistantMessage("a1", false));
    actions.appendTextToken("a1", "Settled answer");
    actions.finalizeMessage("a1");
    actions.finalizeTurn(1500);
    flush();

    const { container } = render(() => (
      <MessageTimeline
        footer={<div data-testid="dag-footer">Orchestrator DAG</div>}
        sessionId={planId}
        turns={() => store.turns}
      />
    ));

    expect(rowIds(container)).toEqual([turnId(), "timeline-footer"]);
    const footer = container.querySelector('[data-testid="dag-footer"]');
    expect(footer).not.toBeNull();
    expect(
      (footer?.closest("[data-row-id]") as HTMLElement | null)?.dataset.rowId
    ).toBe("timeline-footer");
    expect(
      container.querySelector('[data-testid="approve-mission"]')
    ).toBeNull();
  });
});
