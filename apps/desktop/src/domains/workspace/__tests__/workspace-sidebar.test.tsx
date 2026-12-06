import type { WorkspaceRowDto } from "@sakti-code/server";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";

import { ArchivedMissions } from "../components/archived-missions";
import { WorkspaceSidebar } from "../components/workspace-sidebar";
import {
  activeWorkspaceId,
  planWorkspaceId,
  resetWorkspaces,
  setProjectWorkspaces,
} from "../stores/workspace-store";

const projectId = "sakti-code";

const rows: WorkspaceRowDto[] = [
  {
    branch: null,
    id: `${projectId}:plan`,
    kind: "plan",
    baseBranch: null,
    goal: null,
    overridesProfile: false,
    pendingApproval: null,
    phase: "done",
    reviewRound: 0,
    specSummary: null,
    name: "Plan",
    projectId,
    status: "todo",
    worktreePath: "/tmp/sakti",
  },
  {
    branch: "wt/session-store",
    id: `${projectId}:mission-session`,
    kind: "mission",
    baseBranch: "main",
    goal: null,
    overridesProfile: false,
    pendingApproval: null,
    phase: "specify",
    reviewRound: 0,
    specSummary: null,
    name: "Simplify session store",
    projectId,
    status: "in_progress",
    worktreePath: "/tmp/sakti/wt-session",
  },
  {
    branch: "wt/solid-v2",
    id: `${projectId}:mission-solid`,
    kind: "mission",
    baseBranch: "main",
    goal: null,
    overridesProfile: false,
    pendingApproval: null,
    phase: "specify",
    reviewRound: 0,
    specSummary: null,
    name: "Solid v2 migration",
    projectId,
    status: "in_review",
    worktreePath: "/tmp/sakti/wt-solid",
  },
  {
    branch: "wt/tailwind-v4",
    id: `${projectId}:mission-tailwind`,
    kind: "mission",
    baseBranch: "main",
    goal: null,
    overridesProfile: false,
    pendingApproval: null,
    phase: "specify",
    reviewRound: 0,
    specSummary: null,
    name: "Setup Tailwind v4",
    projectId,
    status: "archived",
    worktreePath: null,
  },
];

describe(WorkspaceSidebar, () => {
  beforeEach(() => {
    resetWorkspaces();
    setProjectWorkspaces(projectId, rows);
    setActiveProjectId(projectId);
    flush();
  });

  it("renders the pinned Plan workspace active by default", () => {
    render(() => <WorkspaceSidebar />);

    const plan = screen.getByRole("button", { name: /Plan/ });
    expect(plan.getAttribute("aria-pressed")).toBe("true");
    expect(activeWorkspaceId()).toBe(`${projectId}:plan`);
  });

  it("lists active missions with name and branch", () => {
    render(() => <WorkspaceSidebar />);

    expect(
      screen.getByRole("button", { name: /Simplify session store/ })
    ).toBeTruthy();
    expect(screen.getByText("wt/session-store")).toBeTruthy();
  });

  it("switches the active workspace between Plan and missions", async () => {
    render(() => <WorkspaceSidebar />);

    const plan = screen.getByRole("button", { name: /Plan/ });
    const mission = screen.getByRole("button", {
      name: /Simplify session store/,
    });

    await fireEvent.click(mission);
    expect(mission.getAttribute("aria-pressed")).toBe("true");
    expect(plan.getAttribute("aria-pressed")).toBe("false");
    expect(activeWorkspaceId()).toBe(`${projectId}:mission-session`);

    await fireEvent.click(plan);
    expect(plan.getAttribute("aria-pressed")).toBe("true");
    expect(activeWorkspaceId()).toBe(planWorkspaceId());
  });
});

describe(ArchivedMissions, () => {
  beforeEach(() => {
    resetWorkspaces();
    setProjectWorkspaces(projectId, rows);
    setActiveProjectId(projectId);
    flush();
  });

  it("shows the archived count and expands to the archived mission", async () => {
    render(() => (
      <>
        <WorkspaceSidebar />
        <ArchivedMissions />
      </>
    ));

    const toggle = screen.getByRole("button", { name: /Archived \(1\)/ });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByText("Setup Tailwind v4")).toBeNull();

    await fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("Setup Tailwind v4")).toBeTruthy();
    expect(screen.getByText("wt/tailwind-v4")).toBeTruthy();
  });

  it("shows a mission popover on hover and hides it on leave", async () => {
    render(() => <WorkspaceSidebar />);

    const missionButton = screen.getByRole("button", {
      name: /Solid v2 migration/,
    });
    await fireEvent.mouseEnter(missionButton);
    const tooltip = screen.getByRole("tooltip");
    expect(tooltip.textContent).toContain("Solid v2 migration");
    expect(tooltip.textContent).toContain("wt/solid-v2");

    await fireEvent.mouseLeave(missionButton);
    expect(screen.queryByRole("tooltip")).toBeNull();
  });

  it("groups missions by status and hides empty categories", async () => {
    render(() => <WorkspaceSidebar />);

    expect(screen.getByRole("button", { name: /In Progress/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: /In Review/ })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Todo/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Done/ })).toBeNull();

    await fireEvent.click(screen.getByRole("button", { name: /In Progress/ }));
    expect(
      screen.queryByRole("button", { name: /Simplify session store/ })
    ).toBeNull();
  });
});
