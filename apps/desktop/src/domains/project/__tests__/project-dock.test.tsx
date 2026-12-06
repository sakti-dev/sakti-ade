import type { ProjectWithWorkspacesDto } from "@sakti-code/server";
import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import {
  setActiveProjectId,
  setProjects,
} from "~/domains/project/stores/project-store";
import {
  activeWorkspaceId,
  planWorkspaceId,
  resetWorkspaces,
} from "~/domains/workspace/stores/workspace-store";

import { ProjectDock } from "../components/project-dock";

const pickFolderMock = vi.hoisted(() => vi.fn<() => Promise<string | null>>());
const createProjectMock = vi.hoisted(() => vi.fn());
const fetchProjectsMock = vi.hoisted(() => vi.fn());

vi.mock("~/shared/lib/desktop-bridge", () => ({
  pickFolder: () => pickFolderMock(),
}));

vi.mock("~/shared/lib/server-api", () => ({
  createProjectRequest: (...args: unknown[]) => createProjectMock(...args),
  fetchOnboardingStatus: () => Promise.resolve(null),
  fetchProjects: (...args: unknown[]) => fetchProjectsMock(...args),
}));

const existingProject: ProjectWithWorkspacesDto = {
  createdAt: "2026-01-01T00:00:00.000Z",
  defaultBranch: null,
  id: "alpha",
  name: "alpha",
  rootPath: "/tmp/alpha",
  updatedAt: "2026-01-01T00:00:00.000Z",
  workspaces: [
    {
      branch: null,
      id: "alpha:plan",
      kind: "plan",
      baseBranch: null,
      goal: null,
      overridesProfile: false,
      pendingApproval: null,
      phase: "done",
      reviewRound: 0,
      specSummary: null,
      name: "Plan",
      projectId: "alpha",
      status: "todo",
      worktreePath: "/tmp/alpha",
    },
  ],
};

const createdProject: ProjectWithWorkspacesDto = {
  createdAt: "2026-01-02T00:00:00.000Z",
  defaultBranch: null,
  id: "new-repo",
  name: "new-repo",
  rootPath: "/home/dev/new-repo",
  updatedAt: "2026-01-02T00:00:00.000Z",
  workspaces: [
    {
      branch: null,
      id: "new-repo:plan",
      kind: "plan",
      baseBranch: null,
      goal: null,
      overridesProfile: false,
      pendingApproval: null,
      phase: "done",
      reviewRound: 0,
      specSummary: null,
      name: "Plan",
      projectId: "new-repo",
      status: "todo",
      worktreePath: "/home/dev/new-repo",
    },
  ],
};

describe(ProjectDock, () => {
  beforeEach(() => {
    pickFolderMock.mockReset();
    createProjectMock.mockReset();
    fetchProjectsMock.mockReset();
    resetWorkspaces();
    setProjects([]);
    setActiveProjectId("");
    // Seed one existing project through the server-sync path.
    fetchProjectsMock.mockResolvedValue([existingProject]);
  });

  it("renders registered projects and an add button", async () => {
    const { syncProjectsFromServer } = await import("../lib/runtime-sync");
    await syncProjectsFromServer();
    flush();

    render(() => <ProjectDock />);

    expect(screen.getByRole("button", { name: "alpha" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Add project" })).toBeTruthy();
  });

  it("adds a picked folder as a project and switches to its Plan workspace", async () => {
    pickFolderMock.mockResolvedValue("/home/dev/new-repo");
    createProjectMock.mockResolvedValue(createdProject);
    fetchProjectsMock.mockResolvedValue([existingProject, createdProject]);

    const { syncProjectsFromServer } = await import("../lib/runtime-sync");
    await syncProjectsFromServer();

    render(() => <ProjectDock />);

    await fireEvent.click(screen.getByRole("button", { name: "Add project" }));

    await waitFor(() => {
      expect(createProjectMock).toHaveBeenCalledWith("/home/dev/new-repo");
    });
    await waitFor(() => {
      expect(
        screen
          .getByRole("button", { name: "new-repo" })
          .getAttribute("aria-pressed")
      ).toBe("true");
    });
    expect(activeWorkspaceId()).toBe("new-repo:plan");
    expect(planWorkspaceId()).toBe("new-repo:plan");
  });

  it("does nothing when the folder picker is cancelled", async () => {
    pickFolderMock.mockResolvedValue(null);

    const { syncProjectsFromServer } = await import("../lib/runtime-sync");
    await syncProjectsFromServer();

    render(() => <ProjectDock />);

    await fireEvent.click(screen.getByRole("button", { name: "Add project" }));

    await Promise.resolve();
    expect(createProjectMock).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "new-repo" })).toBeNull();
  });
});
