import type { ProjectWithWorkspacesDto } from "@sakti-code/server";
import { createMemo, createSignal, flush } from "solid-js";

export interface Project {
  id: string;
  initials: string;
  name: string;
  path: string;
  defaultBranch: string | null;
}

/** Dock initials from a project name, e.g. "Sakti Code" → "SC". */
export const projectInitials = (name: string): string => {
  const words = name.split(/[\s\-_.]+/u).filter((word) => word.length > 0);
  if (words.length === 0) {
    return "?";
  }
  if (words.length === 1) {
    return words[0].slice(0, 2).toUpperCase();
  }
  return `${words[0][0]}${words[1][0]}`.toUpperCase();
};

export const toProject = (dto: ProjectWithWorkspacesDto): Project => ({
  defaultBranch: dto.defaultBranch,
  id: dto.id,
  initials: projectInitials(dto.name),
  name: dto.name,
  path: dto.rootPath,
});

// Projects are server-synced (SQLite via GET /projects); the store starts
// empty and hydrates once the runtime connects.
const [projects, setProjectsSignal] = createSignal<Project[]>([]);
const [activeProjectId, setActiveProjectIdSignal] = createSignal<string>("");

const setActiveProjectId = (projectId: string): void => {
  flush(() => {
    setActiveProjectIdSignal(projectId);
  });
};

const setProjects = (next: readonly Project[]): void => {
  flush(() => {
    setProjectsSignal([...next]);
    const current = activeProjectId();
    const stillExists = next.some((project) => project.id === current);
    if (!stillExists) {
      setActiveProjectIdSignal(next[0]?.id ?? "");
    }
  });
};

const addProject = (project: Project): void => {
  flush(() => {
    setProjectsSignal((prev) =>
      prev.some((candidate) => candidate.id === project.id)
        ? prev.map((candidate) =>
            candidate.id === project.id ? project : candidate
          )
        : [...prev, project]
    );
    if (activeProjectId() === "") {
      setActiveProjectIdSignal(project.id);
    }
  });
};

const removeProject = (projectId: string): void => {
  flush(() => {
    setProjectsSignal((prev) => prev.filter((p) => p.id !== projectId));
    if (activeProjectId() === projectId) {
      setActiveProjectIdSignal(projects()[0]?.id ?? "");
    }
  });
};

const activeProject = createMemo(
  () => projects().find((p) => p.id === activeProjectId()) ?? projects()[0]
);

export {
  activeProject,
  activeProjectId,
  addProject,
  projects,
  removeProject,
  setActiveProjectId,
  setProjects,
};
