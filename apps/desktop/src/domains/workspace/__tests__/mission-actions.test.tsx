import type { WorkspaceRowDto } from "@sakti-code/server";
import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import {
  activeTabId,
  resetTabs,
  SPEC_TAB_ID,
} from "~/domains/tabs/stores/tabs-store";
import type { MissionActionResult } from "~/shared/lib/server-api";

import { MissionActions } from "../components/mission-actions";
import {
  activeWorkspaceId,
  completeMissionMerge,
  missions,
  planApproval,
  resetWorkspaces,
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "../stores/workspace-store";

const runMissionActionMock = vi.hoisted(() => vi.fn());
const fetchWorkspaceBranchesMock = vi.hoisted(() => vi.fn());

vi.mock(import("~/shared/lib/server-api"), () => ({
  fetchWorkspaceBranches: (...args: unknown[]) =>
    fetchWorkspaceBranchesMock(...args),
  runMissionAction: (...args: unknown[]) => runMissionActionMock(...args),
}));

const projectId = "sakti-code";

const planRow = (
  overrides: Partial<WorkspaceRowDto> = {}
): WorkspaceRowDto => ({
  baseBranch: null,
  branch: null,
  goal: null,
  id: `${projectId}:plan`,
  kind: "plan",
  name: "Plan",
  overridesProfile: false,
  pendingApproval: null,
  phase: "done",
  projectId,
  verifyRound: 0,
  specSummary: null,
  status: "todo",
  worktreePath: "/tmp/sakti",
  ...overrides,
});

const missionRow = (
  overrides: Partial<WorkspaceRowDto> = {}
): WorkspaceRowDto => ({
  baseBranch: "main",
  branch: "sakti/timeline-divider",
  goal: "Ship the timeline divider",
  id: `${projectId}:timeline-divider`,
  kind: "mission",
  name: "Timeline Divider",
  overridesProfile: false,
  pendingApproval: null,
  phase: "specify",
  projectId,
  verifyRound: 0,
  specSummary: null,
  status: "todo",
  worktreePath: "/tmp/sakti/worktrees/timeline-divider",
  ...overrides,
});

const gatedRow = missionRow({
  pendingApproval: {
    branchName: "sakti/timeline-divider",
    kind: "approve_build",
    requestedAt: "2026-01-01T00:00:00.000Z",
    shortSummary: "Split compaction noise into one divider.",
    specSummary:
      "# Plan\n\nSplit compaction noise into one divider with tests.",
  },
  specSummary: "# Plan\n\nSplit compaction noise into one divider with tests.",
});

const inReviewRow = missionRow({
  phase: "verify",
  verifyRound: 2,
  specSummary: "Split compaction noise into one divider.",
  status: "in_review",
});

const seedMission = (mission: WorkspaceRowDto): void => {
  resetWorkspaces();
  resetTabs();
  setProjectWorkspaces(projectId, [planRow(), mission]);
  setActiveProjectId(projectId);
  setActiveWorkspaceId(mission.id);
  flush();
};

const seedPlanProposal = (): void => {
  resetWorkspaces();
  resetTabs();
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
  setActiveWorkspaceId(`${projectId}:plan`);
  flush();
};

const answer = (result: MissionActionResult): void => {
  runMissionActionMock.mockResolvedValue(result);
};

describe(MissionActions, () => {
  beforeEach(() => {
    runMissionActionMock.mockReset();
    fetchWorkspaceBranchesMock.mockReset();
    fetchWorkspaceBranchesMock.mockResolvedValue({
      branches: ["main"],
      currentBranch: "main",
    });
    resetWorkspaces();
    resetTabs();
    setActiveProjectId(projectId);
  });

  it("renders ApproveMissionCard on Plan and creates or dismisses the Mission", async () => {
    seedPlanProposal();
    answer({
      conflict: null,
      error: null,
      mission: missionRow(),
    });

    render(() => <MissionActions />);

    expect(screen.getByTestId("approve-mission")).toBeTruthy();
    expect(screen.getByText("Timeline Divider")).toBeTruthy();
    expect(screen.getByTestId("mission-workflow-badge").textContent).toBe(
      "full"
    );
    expect(screen.getByText("sakti/timeline-divider")).toBeTruthy();

    await fireEvent.click(
      screen.getByRole("button", { name: /Open Proposal\.md/ })
    );
    expect(activeTabId()).toBe(SPEC_TAB_ID);

    await fireEvent.click(
      screen.getByRole("button", { name: /Create Mission/i })
    );

    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(
        `${projectId}:plan`,
        "approve-mission",
        {
          mode: undefined,
        }
      );
    });
    await waitFor(() => {
      expect(activeWorkspaceId()).toBe(`${projectId}:timeline-divider`);
    });
    expect(planApproval()).toBeNull();
    expect(missions()).toHaveLength(1);
  });

  it("dismisses a staged Mission proposal on Plan without creating a Mission", async () => {
    seedPlanProposal();
    answer({
      conflict: null,
      error: null,
      mission: planRow({ pendingApproval: null }),
    });

    render(() => <MissionActions />);

    await fireEvent.click(screen.getByRole("button", { name: /Dismiss/i }));

    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(
        `${projectId}:plan`,
        "dismiss-mission",
        {
          mode: undefined,
        }
      );
    });
    await waitFor(() => {
      expect(screen.queryByTestId("approve-mission")).toBeNull();
    });
    expect(missions()).toHaveLength(0);
  });

  it("shows the compact Specification Ready gate, opens the spec, and approves seq build", async () => {
    seedMission(gatedRow);
    answer({
      conflict: null,
      error: null,
      mission: missionRow({
        phase: "build",
        pendingApproval: null,
        specSummary:
          "# Plan\n\nSplit compaction noise into one divider with tests.",
        status: "in_progress",
      }),
    });

    render(() => <MissionActions />);

    expect(screen.getByTestId("approve-to-build")).toBeTruthy();
    expect(
      screen.getByText("Split compaction noise into one divider.")
    ).toBeTruthy();

    await fireEvent.click(screen.getByRole("button", { name: /Open Spec/ }));
    expect(activeTabId()).toBe(SPEC_TAB_ID);

    // Mode menu exposes all three build modes, and `seq` stays the default submit.
    await fireEvent.click(
      screen.getByRole("button", { name: "Choose build execution mode" })
    );
    const dagItem = await screen.findByRole("menuitemradio", {
      name: /Parallel · Wait for Unblocked/,
    });
    const maxItem = screen.getByRole("menuitemradio", {
      name: /Max Parallel · Contract-First/,
    });
    expect(dagItem.getAttribute("aria-disabled")).not.toBe("true");
    expect(maxItem.getAttribute("aria-disabled")).not.toBe("true");

    await fireEvent.click(
      screen.getByRole("button", { name: /Approve & Build/ })
    );

    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(
        `${projectId}:timeline-divider`,
        "approve-build",
        { mode: "seq" }
      );
    });
    await waitFor(() => {
      expect(screen.queryByTestId("approve-to-build")).toBeNull();
    });
    expect(missions()[0]?.phase).toBe("build");
    expect(missions()[0]?.status).toBe("in_progress");
  });

  it("shows inline conflict feedback when a header merge hits conflicts", async () => {
    seedMission(inReviewRow);
    answer({
      conflict: {
        conflicts: ["README.md"],
        message: "merge conflict in 1 file(s): README.md",
      },
      error: null,
      mission: inReviewRow,
    });

    render(() => <MissionActions />);

    await completeMissionMerge(`${projectId}:timeline-divider`);

    await waitFor(() => {
      expect(screen.getByTestId("mission-feedback")).toBeTruthy();
    });
    expect(screen.getByTestId("mission-feedback").textContent).toContain(
      "merge conflict in 1 file(s): README.md"
    );
    expect(missions()[0]?.status).toBe("in_review");
  });

  it("renders simplified footer copy and lets user pick a source branch before creating", async () => {
    seedPlanProposal();
    fetchWorkspaceBranchesMock.mockResolvedValue({
      branches: ["main", "feat/custom"],
      currentBranch: "main",
    });
    answer({
      conflict: null,
      error: null,
      mission: missionRow({ baseBranch: "feat/custom" }),
    });

    render(() => <MissionActions />);

    expect(screen.queryByText(/Creates worktree/i)).toBeNull();
    expect(screen.queryByText(/Profile default/i)).toBeNull();
    expect(screen.queryByText(/starts Specify/i)).toBeNull();
    expect(screen.getByText("From")).toBeTruthy();

    await fireEvent.click(
      screen.getByRole("button", { name: "Source branch" })
    );
    const customBranchItem = await screen.findByRole("menuitemradio", {
      name: "feat/custom",
    });
    await fireEvent.click(customBranchItem);

    await fireEvent.click(
      screen.getByRole("button", { name: /Create Mission/i })
    );

    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(
        `${projectId}:plan`,
        "approve-mission",
        {
          baseBranch: "feat/custom",
          mode: undefined,
        }
      );
    });
  });

  it("shows the inline Ready for Review card for in_review Missions and triggers Complete & Merge / Mark Done", async () => {
    seedMission(inReviewRow);
    answer({
      conflict: null,
      error: null,
      mission: missionRow({
        phase: "done",
        status: "done",
        worktreePath: null,
      }),
    });

    render(() => <MissionActions />);

    expect(screen.getByTestId("review-ready")).toBeTruthy();
    expect(screen.getByText("Ready for Review")).toBeTruthy();

    await fireEvent.click(screen.getByTestId("review-complete-merge"));

    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(
        `${projectId}:timeline-divider`,
        "complete-merge",
        { mode: undefined }
      );
    });
    await waitFor(() => {
      expect(screen.queryByTestId("review-ready")).toBeNull();
    });
  });

  it("requires confirmation before Mark Done on Ready for Review card", async () => {
    seedMission(inReviewRow);
    answer({
      conflict: null,
      error: null,
      mission: missionRow({
        phase: "done",
        status: "done",
      }),
    });

    render(() => <MissionActions />);

    await fireEvent.click(screen.getByTestId("review-mark-done"));
    expect(await screen.findByTestId("mark-done-confirm-dialog")).toBeTruthy();
    expect(runMissionActionMock).not.toHaveBeenCalled();

    await fireEvent.click(screen.getByTestId("mark-done-confirm"));

    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(
        `${projectId}:timeline-divider`,
        "mark-done",
        { mode: undefined }
      );
    });
    await waitFor(() => {
      expect(screen.queryByTestId("review-ready")).toBeNull();
    });
  });

  it("hides OnboardingMissionCard until the onboarding agent stages approve_onboarding, then completes on confirm", async () => {
    const activeOnboarding = missionRow({
      branch: "main",
      id: `${projectId}:project-onboarding`,
      name: "Project Onboarding",
      pendingApproval: null,
      phase: "onboarding",
      specSummary: null,
      status: "in_progress",
      workflow: "onboarding",
      worktreePath: null,
    });
    seedMission(activeOnboarding);
    const { unmount } = render(() => <MissionActions />);
    expect(screen.queryByTestId("onboarding-mission")).toBeNull();
    unmount();

    const gatedOnboarding = missionRow({
      branch: "main",
      id: `${projectId}:project-onboarding`,
      name: "Project Onboarding",
      pendingApproval: {
        kind: "approve_onboarding",
        requestedAt: "2026-04-17T00:00:00.000Z",
        summary: "## Stack\n\nBun + SolidJS",
      },
      phase: "onboarding",
      specSummary: "## Stack\n\nBun + SolidJS",
      status: "in_progress",
      workflow: "onboarding",
      worktreePath: null,
    });
    seedMission(gatedOnboarding);
    answer({
      conflict: null,
      error: null,
      mission: {
        ...gatedOnboarding,
        pendingApproval: null,
        phase: "done",
        status: "done",
      },
    });

    render(() => <MissionActions />);

    expect(screen.getByTestId("onboarding-mission")).toBeTruthy();
    expect(screen.getByText("Onboarding Ready")).toBeTruthy();
    expect(screen.getByTestId("onboarding-confirm-done")).toBeTruthy();

    await fireEvent.click(
      screen.getByRole("button", { name: /Open Summary/iu })
    );
    expect(activeTabId()).toBe(SPEC_TAB_ID);

    await fireEvent.click(screen.getByTestId("onboarding-confirm-done"));

    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(
        `${projectId}:project-onboarding`,
        "mark-done",
        {
          commit: true,
          commitMessage: "chore: configure project onboarding",
          mode: undefined,
        }
      );
    });
    await waitFor(() => {
      expect(screen.queryByTestId("onboarding-mission")).toBeNull();
    });
  });
});
