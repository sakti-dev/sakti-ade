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

vi.mock(import("~/shared/lib/server-api"), () => ({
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
  reviewRound: 0,
  specSummary: "# Architecture Plan\n\n- Step 1: Add gate\n- Step 2: Test",
  status: "todo",
  worktreePath: "/tmp/wt",
};

describe(SpecViewer, () => {
  beforeEach(() => {
    runMissionActionMock.mockReset();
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
});
