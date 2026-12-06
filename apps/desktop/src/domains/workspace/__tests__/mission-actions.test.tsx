import type { WorkspaceRowDto } from "@sakti-code/server";
import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import type { MissionActionResult } from "~/shared/lib/server-api";

import { MissionActions } from "../components/mission-actions";
import {
  archivedMissions,
  activeWorkspaceId,
  missions,
  resetWorkspaces,
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "../stores/workspace-store";

const runMissionActionMock = vi.hoisted(() => vi.fn());

vi.mock("~/shared/lib/server-api", () => ({
  runMissionAction: (...args: unknown[]) => runMissionActionMock(...args),
}));

const projectId = "sakti-code";

const planRow: WorkspaceRowDto = {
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
  reviewRound: 0,
  specSummary: null,
  status: "todo",
  worktreePath: "/tmp/sakti",
};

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
  reviewRound: 0,
  specSummary: null,
  status: "todo",
  worktreePath: "/tmp/sakti/worktrees/timeline-divider",
  ...overrides,
});

const gatedRow = missionRow({
  overridesProfile: false,
  pendingApproval: {
    branchName: "sakti/timeline-divider",
    kind: "approve_build",
    requestedAt: "2026-01-01T00:00:00.000Z",
    specSummary: "Split compaction noise into one divider.",
  },
  specSummary: "Split compaction noise into one divider.",
});

const inReviewRow = missionRow({
  phase: "review",
  reviewRound: 2,
  specSummary: "Split compaction noise into one divider.",
  status: "in_review",
});

const seed = (mission: WorkspaceRowDto): void => {
  resetWorkspaces();
  setProjectWorkspaces(projectId, [planRow, mission]);
  setActiveProjectId(projectId);
  setActiveWorkspaceId(mission.id);
  flush();
};

const answer = (result: MissionActionResult): void => {
  runMissionActionMock.mockResolvedValue(result);
};

describe(MissionActions, () => {
  beforeEach(() => {
    runMissionActionMock.mockReset();
    resetWorkspaces();
    setActiveProjectId(projectId);
  });

  it("shows the Approve to Build gate and advances on approval", async () => {
    seed(gatedRow);
    answer({
      conflict: null,
      error: null,
      mission: missionRow({
        phase: "build",
        overridesProfile: false,
        pendingApproval: null,
        specSummary: "Split compaction noise into one divider.",
        status: "in_progress",
      }),
    });

    render(() => <MissionActions />);

    expect(screen.getByTestId("approve-to-build")).toBeTruthy();
    expect(
      screen.getByText("Split compaction noise into one divider.")
    ).toBeTruthy();
    expect(screen.getByText("sakti/timeline-divider")).toBeTruthy();

    await fireEvent.click(
      screen.getByRole("button", { name: "Approve to Build" })
    );

    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(
        `${projectId}:timeline-divider`,
        "approve-build"
      );
    });
    await waitFor(() => {
      expect(screen.queryByTestId("approve-to-build")).toBeNull();
    });
    expect(missions()[0]?.phase).toBe("build");
    expect(missions()[0]?.status).toBe("in_progress");
  });

  it("renders In Review controls and merges cleanly", async () => {
    seed(inReviewRow);
    answer({
      conflict: null,
      error: null,
      mission: missionRow({
        phase: "done",
        reviewRound: 2,
        status: "done",
        worktreePath: null,
      }),
    });

    render(() => <MissionActions />);

    expect(screen.getByTestId("mission-review-actions")).toBeTruthy();
    expect(
      screen.getByRole("button", { name: "Complete & Merge" })
    ).toBeTruthy();
    expect(screen.getByRole("button", { name: "Mark Done" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Archive" })).toBeTruthy();

    await fireEvent.click(
      screen.getByRole("button", { name: "Complete & Merge" })
    );

    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(
        `${projectId}:timeline-divider`,
        "complete-merge"
      );
    });
    await waitFor(() => {
      expect(screen.getByTestId("mission-done-actions")).toBeTruthy();
    });
    expect(screen.queryByTestId("mission-review-actions")).toBeNull();
    expect(missions()[0]?.status).toBe("done");
  });

  it("keeps the Mission In Review and shows the conflict inline", async () => {
    seed(inReviewRow);
    answer({
      conflict: {
        conflicts: ["README.md"],
        message: "merge conflict in 1 file(s): README.md",
      },
      error: null,
      mission: inReviewRow,
    });

    render(() => <MissionActions />);

    await fireEvent.click(
      screen.getByRole("button", { name: "Complete & Merge" })
    );

    await waitFor(() => {
      expect(screen.getByTestId("mission-feedback")).toBeTruthy();
    });
    expect(screen.getByTestId("mission-feedback").textContent).toContain(
      "merge conflict in 1 file(s): README.md"
    );
    expect(screen.getByTestId("mission-review-actions")).toBeTruthy();
    expect(missions()[0]?.status).toBe("in_review");
  });

  it("marks a Mission done without merging, then archives it", async () => {
    seed(inReviewRow);
    answer({
      conflict: null,
      error: null,
      mission: missionRow({ phase: "done", reviewRound: 2, status: "done" }),
    });

    render(() => <MissionActions />);

    await fireEvent.click(screen.getByRole("button", { name: "Mark Done" }));

    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(
        `${projectId}:timeline-divider`,
        "mark-done"
      );
    });
    await waitFor(() => {
      expect(screen.getByTestId("mission-done-actions")).toBeTruthy();
    });
    // The worktree and branch survive Mark Done for external-PR workflows.
    expect(missions()[0]?.worktreePath).toBe(
      "/tmp/sakti/worktrees/timeline-divider"
    );

    answer({
      conflict: null,
      error: null,
      mission: missionRow({
        phase: "done",
        status: "archived",
        worktreePath: null,
      }),
    });

    await fireEvent.click(screen.getByRole("button", { name: "Archive" }));

    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(
        `${projectId}:timeline-divider`,
        "archive"
      );
    });
    await waitFor(() => {
      expect(archivedMissions()).toHaveLength(1);
    });
    expect(missions()).toHaveLength(0);
    expect(archivedMissions()[0]?.id).toBe(`${projectId}:timeline-divider`);
    // Archiving the active Mission falls back to the pinned Plan workspace.
    expect(activeWorkspaceId()).toBe(`${projectId}:plan`);
  });

  it("surfaces a server failure instead of silently doing nothing", async () => {
    seed(inReviewRow);
    answer({
      conflict: null,
      error: "only an In Review Mission can be merged",
      mission: null,
    });

    render(() => <MissionActions />);

    await fireEvent.click(
      screen.getByRole("button", { name: "Complete & Merge" })
    );

    await waitFor(() => {
      expect(screen.getByTestId("mission-feedback")?.textContent).toContain(
        "only an In Review Mission can be merged"
      );
    });
  });
});
