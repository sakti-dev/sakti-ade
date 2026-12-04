import { createMemo, createSignal } from "solid-js";

export interface Project {
  id: string;
  initials: string;
  name: string;
  path: string;
}

const DEFAULT_PROJECTS: Project[] = [
  {
    id: "sakti-code",
    name: "sakti-code-new",
    initials: "SC",
    path: "~/CODE/sakti-code-new",
  },
  {
    id: "api-gateway",
    name: "api-gateway",
    initials: "AG",
    path: "~/CODE/api-gateway",
  },
  {
    id: "docs-site",
    name: "docs-site",
    initials: "DS",
    path: "~/CODE/docs-site",
  },
];

const [projects] = createSignal<Project[]>(DEFAULT_PROJECTS);
const [activeProjectId, setActiveProjectId] = createSignal<string>(
  DEFAULT_PROJECTS[0].id
);

const activeProject = createMemo(
  () => projects().find((p) => p.id === activeProjectId()) ?? projects()[0]
);

export { activeProject, activeProjectId, projects, setActiveProjectId };
