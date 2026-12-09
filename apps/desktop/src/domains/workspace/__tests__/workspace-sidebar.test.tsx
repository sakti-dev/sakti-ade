import type { ServerEvent, WorkspaceRowDto } from "@sakti-code/server";
import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import {
  connectChatRuntime,
  resetChat,
} from "~/domains/chat/stores/chat-store";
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
    verifyRound: 0,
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
    verifyRound: 0,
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
    verifyRound: 0,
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
    verifyRound: 0,
    specSummary: null,
    name: "Setup Tailwind v4",
    projectId,
    status: "archived",
    worktreePath: null,
  },
];

describe(WorkspaceSidebar, () => {
  beforeEach(() => {
    resetChat();
    resetWorkspaces();
    setProjectWorkspaces(projectId, rows);
    setActiveProjectId(projectId);
    flush();
  });

  afterEach(() => {
    resetChat();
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
    resetChat();
    resetWorkspaces();
    setProjectWorkspaces(projectId, rows);
    setActiveProjectId(projectId);
    flush();
  });

  afterEach(() => {
    resetChat();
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
    await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());
  });

  it("keeps the popover open when the pointer moves from the row onto it", async () => {
    render(() => <WorkspaceSidebar />);

    const missionButton = screen.getByRole("button", {
      name: /Solid v2 migration/,
    });
    await fireEvent.mouseEnter(missionButton);
    const tooltip = screen.getByRole("tooltip");

    await fireEvent.mouseLeave(missionButton);
    await fireEvent.mouseEnter(tooltip);
    await new Promise((resolve) => {
      setTimeout(resolve, 400);
    });
    flush();
    expect(screen.queryByRole("tooltip")).not.toBeNull();

    await fireEvent.mouseLeave(tooltip);
    await waitFor(() => expect(screen.queryByRole("tooltip")).toBeNull());
  });

  it("renders a long mission goal as Markdown inside a height-capped scroll area", async () => {
    setProjectWorkspaces(projectId, [
      ...rows.filter((row) => row.id !== `${projectId}:mission-solid`),
      {
        ...rows[2]!,
        goal: "## Why\n\nLong rationale.\n\n## Scope\n\n- first item\n- second item",
      },
    ]);
    flush();
    render(() => <WorkspaceSidebar />);

    await fireEvent.mouseEnter(
      screen.getByRole("button", { name: /Solid v2 migration/ })
    );
    await flush();
    const tooltip = screen.getByRole("tooltip");
    const scroller = tooltip.querySelector("[data-slot='mission-popover-scroll']");
    expect(scroller).not.toBeNull();
    expect(scroller?.className).toContain("overflow-y-auto");
    expect(scroller?.className).toContain("max-h-");
    expect(scroller?.querySelector("h2")?.textContent).toBe("Why");
    expect(scroller?.querySelectorAll("li")).toHaveLength(2);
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

  it("shows the animated dot grid on Plan and Mission items while streaming", () => {
    let onEvent: ((event: ServerEvent) => void) | undefined;
    const mockClient = {
      onEvent: (listener: (event: ServerEvent) => void) => {
        onEvent = listener;
        return () => {
          onEvent = undefined;
        };
      },
      send: () => true,
    } as unknown as Parameters<typeof connectChatRuntime>[0];

    connectChatRuntime(mockClient, "http://127.0.0.1:4000", "tok");
    render(() => <WorkspaceSidebar />);

    expect(screen.queryAllByTestId("working-indicator")).toHaveLength(0);

    onEvent?.({
      seq: 1,
      turnId: "turn-plan",
      type: "turn.ack",
      userBlockId: "u-plan",
      workspaceId: `${projectId}:plan`,
    });
    flush();

    const plan = screen.getByRole("button", { name: /Plan/ });
    expect(
      plan.querySelector("[data-testid='working-indicator']")
    ).not.toBeNull();

    onEvent?.({
      seq: 2,
      turnId: "turn-mission",
      type: "turn.ack",
      userBlockId: "u-mission",
      workspaceId: `${projectId}:mission-session`,
    });
    flush();

    const mission = screen.getByRole("button", {
      name: /Simplify session store/,
    });
    expect(
      mission.querySelector("[data-testid='working-indicator']")
    ).not.toBeNull();
  });
});
