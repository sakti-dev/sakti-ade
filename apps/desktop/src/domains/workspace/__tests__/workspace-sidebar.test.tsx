import { fireEvent, render, screen } from "@solidjs/testing-library";
import { beforeEach, describe, expect, it } from "vitest";

import { setActiveProjectId } from "../../project/stores/project-store";
import { ArchivedMissions } from "../components/archived-missions";
import { WorkspaceSidebar } from "../components/workspace-sidebar";
import {
  activeWorkspaceId,
  PLAN_WORKSPACE_ID,
  resetWorkspaces,
} from "../stores/workspace-store";

describe(WorkspaceSidebar, () => {
  beforeEach(() => {
    resetWorkspaces();
    setActiveProjectId("sakti-code");
  });

  it("renders the pinned Plan entry with the main branch badge, active by default", () => {
    render(() => <WorkspaceSidebar />);

    const plan = screen.getByRole("button", { name: /Plan/u });
    expect(plan.getAttribute("aria-pressed")).toBe("true");
    expect(screen.getByText("main")).toBeTruthy();
  });

  it("lists active Missions below Plan with name, goal, and branch", () => {
    render(() => <WorkspaceSidebar />);

    expect(
      screen.getByRole("button", { name: /^Simplify session store/u })
    ).toBeTruthy();
    expect(screen.getByText("wt/session-store")).toBeTruthy();
    expect(screen.getByText(/Remove nested tab state/u)).toBeTruthy();
  });

  it("switches the active workspace when clicking Plan or a Mission", async () => {
    render(() => <WorkspaceSidebar />);

    const plan = screen.getByRole("button", { name: /Plan/u });
    const mission = screen.getByRole("button", {
      name: /^Simplify session store/u,
    });

    await fireEvent.click(mission);
    expect(mission.getAttribute("aria-pressed")).toBe("true");
    expect(plan.getAttribute("aria-pressed")).toBe("false");

    await fireEvent.click(plan);
    expect(plan.getAttribute("aria-pressed")).toBe("true");
    expect(mission.getAttribute("aria-pressed")).toBe("false");
    expect(activeWorkspaceId()).toBe(PLAN_WORKSPACE_ID);
  });
});

describe(ArchivedMissions, () => {
  beforeEach(() => {
    resetWorkspaces();
    setActiveProjectId("sakti-code");
  });

  it("shows the archived count pinned above the dock and expands on click", async () => {
    render(() => (
      <>
        <WorkspaceSidebar />
        <ArchivedMissions />
      </>
    ));

    const toggle = screen.getByRole("button", { name: /Archived \(1\)/u });
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(screen.queryByText("Setup Tailwind v4")).toBeNull();

    await fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(screen.getByText("Setup Tailwind v4")).toBeTruthy();
    expect(screen.getByText("wt/tailwind-v4")).toBeTruthy();
  });

  it("moves an archived mission out of Missions via its archive action", async () => {
    render(() => (
      <>
        <WorkspaceSidebar />
        <ArchivedMissions />
      </>
    ));

    await fireEvent.click(
      screen.getByRole("button", { name: "Archive Solid v2 migration" })
    );

    expect(
      screen.queryByRole("button", { name: /Solid v2 migration/u })
    ).toBeNull();
    expect(
      screen.getByRole("button", { name: /Archived \(2\)/u })
    ).toBeTruthy();

    await fireEvent.click(
      screen.getByRole("button", { name: /Archived \(2\)/u })
    );
    expect(screen.getByText("Solid v2 migration")).toBeTruthy();
  });
});
