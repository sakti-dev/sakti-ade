import type { WorkspaceRowDto } from "@sakti-code/server";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";

import {
  activeWorkspace,
  activeWorkspaceId,
  addMission,
  archivedMissions,
  archiveMission,
  missions,
  planWorkspaceId,
  resetWorkspaces,
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "../stores/workspace-store";

const planRow = (projectId: string): WorkspaceRowDto => ({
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
  worktreePath: `/tmp/${projectId}`,
});

const missionRow = (
  projectId: string,
  id: string,
  status: WorkspaceRowDto["status"] = "in_progress"
): WorkspaceRowDto => ({
  branch: `sakti/${id}`,
  id,
  kind: "mission",
  baseBranch: "main",
  goal: null,
  overridesProfile: false,
  pendingApproval: null,
  phase: "specify",
  verifyRound: 0,
  specSummary: null,
  name: id,
  projectId,
  status,
  worktreePath: `/tmp/${projectId}/worktrees/${id}`,
});

describe("workspace store", () => {
  beforeEach(() => {
    resetWorkspaces();
    setProjectWorkspaces("sakti-code", [planRow("sakti-code")]);
    setActiveProjectId("sakti-code");
    // Solid 2 commits signal writes on a microtask; flush so reads see them.
    flush();
  });

  it("starts with the server-synced Plan workspace pinned and active", () => {
    expect(activeWorkspaceId()).toBe("sakti-code:plan");
    expect(activeWorkspace()).toStrictEqual({ type: "plan" });
    expect(missions()).toStrictEqual([]);
    expect(archivedMissions()).toStrictEqual([]);
  });

  it("falls back to the composed plan id before the server sync lands", () => {
    setActiveProjectId("api-gateway");
    flush();
    expect(planWorkspaceId()).toBe("api-gateway:plan");
    expect(activeWorkspaceId()).toBe("api-gateway:plan");
  });

  it("hydrates mission workspaces from the server and activates the plan by default", () => {
    setProjectWorkspaces("sakti-code", [
      planRow("sakti-code"),
      missionRow("sakti-code", "sakti-code:mission-1"),
    ]);
    flush();

    expect(missions().map((m) => m.id)).toStrictEqual(["sakti-code:mission-1"]);
    expect(activeWorkspaceId()).toBe("sakti-code:plan");
  });

  it("switches between Plan and mission workspaces by server id", () => {
    setProjectWorkspaces("sakti-code", [
      planRow("sakti-code"),
      missionRow("sakti-code", "sakti-code:mission-1"),
    ]);
    flush();

    setActiveWorkspaceId("sakti-code:mission-1");
    expect(activeWorkspaceId()).toBe("sakti-code:mission-1");
    expect(activeWorkspace()).toStrictEqual({
      mission: missions()[0],
      type: "mission",
    });

    setActiveWorkspaceId("sakti-code:plan");
    expect(activeWorkspace()).toStrictEqual({ type: "plan" });
  });

  it("ignores unknown workspace ids", () => {
    setActiveWorkspaceId("sakti-code:does-not-exist");
    flush();
    expect(activeWorkspaceId()).toBe("sakti-code:plan");
  });

  it("archives a server mission into Archived and falls back to Plan", () => {
    setProjectWorkspaces("sakti-code", [
      planRow("sakti-code"),
      missionRow("sakti-code", "sakti-code:mission-1"),
      missionRow("sakti-code", "sakti-code:mission-2"),
    ]);
    flush();
    setActiveWorkspaceId("sakti-code:mission-1");

    archiveMission("sakti-code:mission-1");

    expect(missions().map((m) => m.id)).toStrictEqual(["sakti-code:mission-2"]);
    expect(archivedMissions().map((m) => m.id)).toStrictEqual([
      "sakti-code:mission-1",
    ]);
    expect(activeWorkspaceId()).toBe("sakti-code:plan");
  });

  it("keeps the active mission when a background mission is archived", () => {
    setProjectWorkspaces("sakti-code", [
      planRow("sakti-code"),
      missionRow("sakti-code", "sakti-code:mission-1"),
      missionRow("sakti-code", "sakti-code:mission-2"),
    ]);
    flush();
    setActiveWorkspaceId("sakti-code:mission-1");

    archiveMission("sakti-code:mission-2");

    expect(activeWorkspaceId()).toBe("sakti-code:mission-1");
  });

  it("adds a local mission and activates it", () => {
    addMission({
      approval: null,
      branch: "wt/new",
      id: "sakti-code:mission-new",
      name: "New mission",
      phase: "build",
      verifyRound: 0,
      specSummary: null,
      status: "in_progress",
    });
    flush();

    expect(missions().map((m) => m.id)).toStrictEqual([
      "sakti-code:mission-new",
    ]);
    expect(activeWorkspace()).toStrictEqual({
      mission: missions()[0],
      type: "mission",
    });
  });

  it("isolates workspaces per project and restores active selections", () => {
    setProjectWorkspaces("sakti-code", [
      planRow("sakti-code"),
      missionRow("sakti-code", "sakti-code:mission-1"),
    ]);
    setActiveWorkspaceId("sakti-code:mission-1");
    flush();

    setActiveProjectId("api-gateway");
    flush();
    expect(activeWorkspaceId()).toBe("api-gateway:plan");
    expect(missions()).toStrictEqual([]);

    setActiveProjectId("sakti-code");
    flush();
    expect(activeWorkspaceId()).toBe("sakti-code:mission-1");
  });

  it("keeps a still-valid active id when the server re-syncs", () => {
    setProjectWorkspaces("sakti-code", [
      planRow("sakti-code"),
      missionRow("sakti-code", "sakti-code:mission-1"),
    ]);
    setActiveWorkspaceId("sakti-code:mission-1");
    flush();

    // Re-sync with the same mission: active id preserved.
    setProjectWorkspaces("sakti-code", [
      planRow("sakti-code"),
      missionRow("sakti-code", "sakti-code:mission-1"),
    ]);
    flush();
    expect(activeWorkspaceId()).toBe("sakti-code:mission-1");

    // Mission gone after a re-sync: falls back to Plan.
    setProjectWorkspaces("sakti-code", [planRow("sakti-code")]);
    flush();
    expect(activeWorkspaceId()).toBe("sakti-code:plan");
  });
});
