import { flush } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";

import {
  activeProject,
  activeProjectId,
  addProject,
  projectInitials,
  projects,
  removeProject,
  setActiveProjectId,
  setProjects,
} from "../stores/project-store";

const makeProject = (id: string, name = id) => ({
  defaultBranch: null,
  id,
  initials: projectInitials(name),
  name,
  path: `/tmp/${id}`,
});

describe("project store", () => {
  beforeEach(() => {
    flush(() => {
      setProjects([]);
      setActiveProjectId("");
    });
  });

  it("starts empty and activates the first synced project", () => {
    expect(projects()).toStrictEqual([]);
    expect(activeProjectId()).toBe("");

    setProjects([makeProject("alpha"), makeProject("beta")]);

    expect(activeProjectId()).toBe("alpha");
    expect(activeProject()?.id).toBe("alpha");
  });

  it("computes dock initials from project names", () => {
    expect(projectInitials("sakti-code-new")).toBe("SC");
    expect(projectInitials("api-gateway")).toBe("AG");
    expect(projectInitials("docs")).toBe("DO");
    expect(projectInitials("My Cool App")).toBe("MC");
    expect(projectInitials("")).toBe("?");
  });

  it("keeps a still-registered active project across re-syncs", () => {
    setProjects([makeProject("alpha"), makeProject("beta")]);
    setActiveProjectId("beta");

    setProjects([makeProject("alpha"), makeProject("beta")]);
    flush();

    expect(activeProjectId()).toBe("beta");
  });

  it("falls back to the first project when the active one disappears", () => {
    setProjects([makeProject("alpha"), makeProject("beta")]);
    setActiveProjectId("beta");

    setProjects([makeProject("alpha")]);
    flush();

    expect(activeProjectId()).toBe("alpha");
  });

  it("adds a project without clobbering an existing active selection", () => {
    setProjects([makeProject("alpha")]);

    addProject(makeProject("beta"));

    expect(projects().map((p) => p.id)).toStrictEqual(["alpha", "beta"]);
    expect(activeProjectId()).toBe("alpha");
  });

  it("adds the first project as active when nothing is selected", () => {
    addProject(makeProject("alpha"));

    expect(activeProjectId()).toBe("alpha");
  });

  it("removes a project and re-points the active selection", () => {
    setProjects([makeProject("alpha"), makeProject("beta")]);
    setActiveProjectId("beta");

    removeProject("beta");

    expect(projects().map((p) => p.id)).toStrictEqual(["alpha"]);
    expect(activeProjectId()).toBe("alpha");
  });
});
