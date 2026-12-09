import type { WorkspaceRowDto } from "@sakti-code/server";
import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import {
  resetWorkspaces,
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";

import { SpecViewer } from "../components/spec-viewer";
import { activeTabId, CHAT_TAB_ID, openPlanSpecTab, resetTabs } from "../stores/tabs-store";

const runMissionActionMock = vi.hoisted(() => vi.fn());
const fetchWorkspaceBranchesMock = vi.hoisted(() => vi.fn());
const fetchWorkspaceSpecFilesMock = vi.hoisted(() => vi.fn());

vi.mock(import("~/shared/lib/server-api"), () => ({
  fetchWorkspaceBranches: (...args: unknown[]) => fetchWorkspaceBranchesMock(...args),
  fetchWorkspaceSpecFiles: (...args: unknown[]) => fetchWorkspaceSpecFilesMock(...args),
  runMissionAction: (...args: unknown[]) => runMissionActionMock(...args),
}));

const projectId = "sakti-code";
const missionId = `${projectId}:timeline-divider`;

const gatedMission: WorkspaceRowDto = {
  baseBranch: "main",
  branch: "sakti/timeline-divider",
  goal: "Ship divider",
  id: missionId,
  kind: "mission",
  name: "Timeline Divider",
  overridesProfile: false,
  pendingApproval: {
    branchName: "sakti/timeline-divider",
    kind: "approve_build",
    requestedAt: "2026-01-01T00:00:00.000Z",
    specSummary: "# Architecture Plan\n\n- Step 1: Add gate\n- Step 2: Test",
  },
  phase: "specify",
  projectId,
  verifyRound: 0,
  specSummary: "# Architecture Plan\n\n- Step 1: Add gate\n- Step 2: Test",
  status: "todo",
  worktreePath: "/tmp/wt",
};

describe(SpecViewer, () => {
  beforeEach(() => {
    runMissionActionMock.mockReset();
    fetchWorkspaceBranchesMock.mockReset();
    fetchWorkspaceBranchesMock.mockResolvedValue({
      branches: ["main", "feat/custom"],
      currentBranch: "main",
    });
    fetchWorkspaceSpecFilesMock.mockReset();
    fetchWorkspaceSpecFilesMock.mockResolvedValue({
      dir: ".agents/missions/timeline-divider",
      files: [],
    });
    resetWorkspaces();
    resetTabs();
    setActiveProjectId(projectId);
    setProjectWorkspaces(projectId, [gatedMission]);
    setActiveWorkspaceId(missionId);
    openPlanSpecTab();
    flush();
  });

  it("renders Plan.md spec via Markdown, returns to Chat, and approves build", async () => {
    runMissionActionMock.mockResolvedValue({
      conflict: null,
      error: null,
      mission: {
        ...gatedMission,
        pendingApproval: null,
        phase: "build",
        status: "in_progress",
      },
    });

    render(() => <SpecViewer />);

    expect(screen.getByTestId("spec-viewer")).toBeTruthy();
    expect(screen.getByText("Architecture Plan")).toBeTruthy();
    expect(screen.getByText("sakti/timeline-divider")).toBeTruthy();

    await fireEvent.click(screen.getByRole("button", { name: /Approve & Build/ }));
    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(missionId, "approve-build", {
        mode: "seq",
      });
    });

    await fireEvent.click(screen.getByRole("button", { name: /Chat/ }));
    expect(activeTabId()).toBe(CHAT_TAB_ID);
  });

  it("renders every spec file on disk and switches the Markdown body by pill", async () => {
    fetchWorkspaceSpecFilesMock.mockResolvedValue({
      dir: ".agents/missions/timeline-divider",
      files: [
        { content: "# Timeline Divider\n\n- Split the noise", path: "spec.md" },
        { content: "# DB Ticket\n\n- Add the index", path: "tickets/01-db.md" },
      ],
    });

    render(() => <SpecViewer />);

    const specPill = await screen.findByRole("button", { name: "spec.md" });
    const ticketPill = screen.getByRole("button", { name: "tickets/01-db.md" });
    expect(specPill.getAttribute("aria-pressed")).toBe("true");
    expect(ticketPill.getAttribute("aria-pressed")).toBe("false");
    expect(screen.getByText("2 files")).toBeTruthy();
    expect(screen.getByText("Split the noise")).toBeTruthy();
    expect(screen.queryByText("Add the index")).toBeNull();

    await fireEvent.click(ticketPill);

    expect(ticketPill.getAttribute("aria-pressed")).toBe("true");
    expect(specPill.getAttribute("aria-pressed")).toBe("false");
    expect(screen.getByText("Add the index")).toBeTruthy();
    expect(screen.queryByText("Split the noise")).toBeNull();
  });

  it("renders Plan Mission proposal as Proposal.md Markdown and lets the user create or dismiss", async () => {
    const planId = `${projectId}:plan`;
    const planWithProposal: WorkspaceRowDto = {
      baseBranch: null,
      branch: null,
      goal: null,
      id: planId,
      kind: "plan",
      name: "Plan",
      overridesProfile: false,
      pendingApproval: {
        baseBranch: "main",
        branchPreview: "sakti/clean-proposal",
        goal: "## Scope\n\n- Keep Mission proposal readable in Markdown",
        harnessId: null,
        kind: "approve_mission",
        name: "Clean Proposal",
        requestedAt: "2026-01-01T00:00:00.000Z",
      },
      phase: "done",
      projectId,
      verifyRound: 0,
      specSummary: null,
      status: "todo",
      worktreePath: "/tmp/wt",
    };

    fetchWorkspaceBranchesMock.mockReset();
    fetchWorkspaceBranchesMock.mockResolvedValue({
      branches: ["main", "feat/custom"],
      currentBranch: "main",
    });
    resetWorkspaces();
    resetTabs();
    setActiveProjectId(projectId);
    setProjectWorkspaces(projectId, [planWithProposal]);
    setActiveWorkspaceId(planId);
    openPlanSpecTab("Proposal.md");
    flush();

    runMissionActionMock.mockResolvedValue({
      conflict: null,
      error: null,
      mission: { ...planWithProposal, pendingApproval: null },
    });

    render(() => <SpecViewer />);

    expect(screen.getByText("Proposal.md")).toBeTruthy();
    expect(screen.getByText("Clean Proposal")).toBeTruthy();
    expect(screen.getByText("Keep Mission proposal readable in Markdown")).toBeTruthy();
    expect(screen.getByText("sakti/clean-proposal")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Source branch" }).textContent).toContain("main");

    await fireEvent.click(screen.getByRole("button", { name: /Dismiss/ }));
    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(planId, "dismiss-mission", {
        mode: undefined,
      });
    });
    expect(activeTabId()).toBe(CHAT_TAB_ID);
  });
});
