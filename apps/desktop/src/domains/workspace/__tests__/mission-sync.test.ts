import type { ProjectWithWorkspacesDto, ServerEvent } from "@sakti-code/server";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { activeProjectId } from "~/domains/project/stores/project-store";
import type { WsClient } from "~/shared/lib/ws-client";

import {
  activeWorkspace,
  archivedMissions,
  missions,
  resetWorkspaces,
  setProjectWorkspaces,
} from "../stores/workspace-store";

const fetchProjectsMock = vi.hoisted(() => vi.fn());
const fetchWorkspaceScriptsMock = vi.hoisted(() => vi.fn());
const fetchOnboardingStatusMock = vi.hoisted(() => vi.fn());
const controlScriptMock = vi.hoisted(() => vi.fn());

vi.mock(import("~/shared/lib/server-api"), () => ({
  controlScript: (...args: unknown[]) => controlScriptMock(...args),
  fetchOnboardingStatus: (...args: unknown[]) => fetchOnboardingStatusMock(...args),
  fetchProjects: (...args: unknown[]) => fetchProjectsMock(...args),
  fetchWorkspaceScripts: (...args: unknown[]) => fetchWorkspaceScriptsMock(...args),
  setServerApiConfig: () => {},
}));

const projectId = "sakti-code";

const projectDto = (
  workspaces: ProjectWithWorkspacesDto["workspaces"],
): ProjectWithWorkspacesDto => ({
  createdAt: "2026-01-01T00:00:00.000Z",
  defaultBranch: "main",
  id: projectId,
  name: "Sakti Code",
  rootPath: "/tmp/sakti",
  updatedAt: "2026-01-01T00:00:00.000Z",
  workspaces,
});

const planRow = {
  baseBranch: null,
  branch: null,
  goal: null,
  id: `${projectId}:plan`,
  kind: "plan" as const,
  name: "Plan",
  overridesProfile: false,
  pendingApproval: null,
  phase: "done" as const,
  projectId,
  verifyRound: 0,
  specSummary: null,
  status: "todo" as const,
  worktreePath: "/tmp/sakti",
};

const missionRow = {
  baseBranch: "main",
  branch: "sakti/timeline-divider",
  goal: "Ship the timeline divider",
  id: `${projectId}:timeline-divider`,
  kind: "mission" as const,
  name: "Timeline Divider",
  overridesProfile: false,
  pendingApproval: {
    branchName: "sakti/timeline-divider",
    kind: "approve_build" as const,
    requestedAt: "2026-01-01T00:00:00.000Z",
    specSummary: "Split compaction noise into one divider.",
  },
  phase: "specify" as const,
  projectId,
  verifyRound: 0,
  specSummary: "Split compaction noise into one divider.",
  status: "todo" as const,
  worktreePath: "/tmp/sakti/worktrees/timeline-divider",
};

interface MockWs {
  client: WsClient;
  emit: (event: ServerEvent) => void;
}

const createMockWsClient = (): MockWs => {
  const listeners = new Set<(event: ServerEvent) => void>();
  return {
    client: {
      onEvent: (listener: (event: ServerEvent) => void) => {
        listeners.add(listener);
        return () => {
          listeners.delete(listener);
        };
      },
    } as unknown as WsClient,
    emit: (event) => {
      for (const listener of listeners) {
        listener(event);
      }
    },
  };
};

describe("mission server sync", () => {
  beforeEach(async () => {
    fetchProjectsMock.mockReset();
    fetchWorkspaceScriptsMock.mockReset();
    fetchOnboardingStatusMock.mockReset();
    controlScriptMock.mockReset();
    fetchWorkspaceScriptsMock.mockResolvedValue(null);
    fetchOnboardingStatusMock.mockResolvedValue(null);
    resetWorkspaces();
    const { disconnectScriptsRuntime } = await import("~/domains/tabs/stores/scripts-store");
    disconnectScriptsRuntime();
  });

  it("hydrates Mission phases and the Approve to Build gate from server rows", async () => {
    fetchProjectsMock.mockResolvedValue([projectDto([planRow, missionRow])]);
    const { syncProjectsFromServer } = await import("~/domains/project/lib/runtime-sync");

    await syncProjectsFromServer();
    flush();

    expect(activeProjectId()).toBe(projectId);
    const [mission] = missions();
    expect(mission?.id).toBe(`${projectId}:timeline-divider`);
    expect(mission?.phase).toBe("specify");
    expect(mission?.status).toBe("todo");
    expect(mission?.specSummary).toBe("Split compaction noise into one divider.");
    expect(mission?.verifyRound).toBe(0);
    expect(mission?.approval).toStrictEqual(missionRow.pendingApproval);
    expect(mission?.goal).toBe("Ship the timeline divider");
  });

  it("re-reads projects on projects.changed so the gate and phases stay live", async () => {
    fetchProjectsMock.mockResolvedValueOnce([projectDto([planRow])]);
    const { initializeDesktopRuntime } = await import("~/domains/project/lib/runtime-sync");
    const ws = createMockWsClient();
    initializeDesktopRuntime({ baseUrl: "http://127.0.0.1:1", token: "t" }, ws.client);

    await vi.waitFor(() => {
      expect(fetchProjectsMock).toHaveBeenCalledOnce();
    });
    flush();
    expect(missions()).toHaveLength(0);

    // The gate opens server-side: the broadcast carries no payload, the
    // renderer re-reads the authoritative SQLite rows.
    fetchProjectsMock.mockResolvedValue([projectDto([planRow, missionRow])]);
    ws.emit({
      projectId,
      reason: "mission_created",
      type: "projects.changed",
      workspaceId: `${projectId}:timeline-divider`,
    });

    await vi.waitFor(() => {
      expect(fetchProjectsMock).toHaveBeenCalledTimes(2);
    });
    flush();
    expect(missions()).toHaveLength(1);
    const approval = missions()[0]?.approval;
    expect(approval?.kind).toBe("approve_build");
    expect(approval?.kind === "approve_build" ? approval.specSummary : null).toBe(
      "Split compaction noise into one divider.",
    );
  });

  it("moves an archived Mission out of the active list on the next sync", async () => {
    fetchProjectsMock.mockResolvedValue([projectDto([planRow, missionRow])]);
    const { syncProjectsFromServer } = await import("~/domains/project/lib/runtime-sync");
    await syncProjectsFromServer();
    flush();
    expect(missions()).toHaveLength(1);

    fetchProjectsMock.mockResolvedValue([
      projectDto([planRow, { ...missionRow, status: "archived" as const }]),
    ]);
    await syncProjectsFromServer();
    flush();

    expect(missions()).toHaveLength(0);
    expect(archivedMissions()).toHaveLength(1);
    expect(archivedMissions()[0]?.id).toBe(`${projectId}:timeline-divider`);
  });

  it("keeps the Plan workspace active while a Mission is in review", () => {
    setProjectWorkspaces(projectId, [
      planRow,
      {
        ...missionRow,
        overridesProfile: false,
        pendingApproval: null,
        phase: "verify",
        verifyRound: 2,
        status: "in_review",
      },
    ]);
    flush();

    expect(activeWorkspace()).toStrictEqual({ type: "plan" });
    expect(missions()[0]?.status).toBe("in_review");
    expect(missions()[0]?.verifyRound).toBe(2);
  });
});
