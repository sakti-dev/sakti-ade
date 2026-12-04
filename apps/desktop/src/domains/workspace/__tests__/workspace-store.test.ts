import { flush } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";

import type { Mission } from "../stores/workspace-store";
import {
  activeWorkspace,
  activeWorkspaceId,
  addMission,
  archivedMissions,
  archiveMission,
  missions,
  PLAN_WORKSPACE_ID,
  resetWorkspaces,
  setActiveWorkspaceId,
} from "../stores/workspace-store";

const makeUniqueMission = (): Mission => ({
  id: "mission-unique",
  name: "Unique mission",
  goal: "Only exists in the first project.",
  branch: "wt/unique",
  status: "in_review",
});

describe("workspace store", () => {
  beforeEach(() => {
    resetWorkspaces();
    setActiveProjectId("sakti-code");
    // Solid 2 commits signal writes on a microtask; flush so reads see them.
    flush();
  });

  it("starts with the pinned Plan workspace active and missions below it", () => {
    expect(activeWorkspaceId()).toBe(PLAN_WORKSPACE_ID);
    expect(activeWorkspace()).toStrictEqual({ type: "plan" });
    expect(missions().length).toBeGreaterThan(0);
    expect(archivedMissions().length).toBeGreaterThan(0);
  });

  it("switches the active workspace between Plan and a Mission", () => {
    const [mission] = missions();

    setActiveWorkspaceId(mission.id);
    expect(activeWorkspaceId()).toBe(mission.id);
    expect(activeWorkspace()).toStrictEqual({ type: "mission", mission });

    setActiveWorkspaceId(PLAN_WORKSPACE_ID);
    expect(activeWorkspaceId()).toBe(PLAN_WORKSPACE_ID);
    expect(activeWorkspace()).toStrictEqual({ type: "plan" });
  });

  it("ignores unknown workspace ids", () => {
    setActiveWorkspaceId("mission-does-not-exist");
    expect(activeWorkspaceId()).toBe(PLAN_WORKSPACE_ID);
  });

  it("archives a mission, moving it from Missions to Archived", () => {
    const [mission] = missions();

    setActiveWorkspaceId(mission.id);
    archiveMission(mission.id);

    expect(missions().some((m) => m.id === mission.id)).toBeFalsy();
    expect(archivedMissions().some((m) => m.id === mission.id)).toBeTruthy();
    // Archiving the active mission falls back to the pinned Plan.
    expect(activeWorkspaceId()).toBe(PLAN_WORKSPACE_ID);
  });

  it("keeps the active workspace when archiving a background mission", () => {
    const [active, background] = missions();

    setActiveWorkspaceId(active.id);
    archiveMission(background.id);

    expect(activeWorkspaceId()).toBe(active.id);
  });

  it("adds a mission and activates it", () => {
    const mission = {
      id: "mission-new",
      name: "New mission",
      goal: "Do the thing.",
      branch: "wt/new",
      status: "in_progress",
    } as const;

    addMission(mission);

    expect(missions().some((m) => m.id === mission.id)).toBeTruthy();
    expect(activeWorkspace()).toStrictEqual({ type: "mission", mission });
  });

  it("isolates workspace data per project", () => {
    const unique = makeUniqueMission();
    addMission(unique);

    setActiveProjectId("api-gateway");
    flush();
    expect(activeWorkspaceId()).toBe(PLAN_WORKSPACE_ID);
    expect(missions().some((m) => m.id === unique.id)).toBeFalsy();
    expect(archivedMissions()).toHaveLength(1);
  });

  it("restores project workspace state when switching back", () => {
    const unique = makeUniqueMission();
    addMission(unique);

    setActiveProjectId("api-gateway");
    flush();
    archiveMission(missions()[0].id);

    setActiveProjectId("sakti-code");
    flush();
    expect(activeWorkspaceId()).toBe(unique.id);
    expect(missions().some((m) => m.id === unique.id)).toBeTruthy();
    expect(archivedMissions()).toHaveLength(1);
  });
});
