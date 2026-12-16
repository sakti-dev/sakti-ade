import { cleanup, signal } from "nsh";
import { chooseProjectFolder } from "~/domains/project/project-picker";
import {
  cloneProject,
  listProjects,
  registerProject,
  scopeLimit,
  type Project,
} from "~/domains/project/projects-api";

export function useCaptainProjects() {
  let disposed = false;
  const projects = signal<Project[]>([]);
  const selected = signal<Project[]>([]);
  const projectBusy = signal(false);
  const registryStale = signal(false);
  const projectNotice = signal("");
  let projectRequest: AbortController | undefined;
  const selectedIds = () =>
    selected()
      .map((entry) => entry.project_id)
      .sort();
  const isAvailable = () =>
    selected().every((entry) => projects().some((known) => known.project_id === entry.project_id));
  function changeScope(project: Project, checked: boolean) {
    const current = selected();
    if (!checked) selected.set(current.filter((entry) => entry.project_id !== project.project_id));
    else if (
      current.length < scopeLimit &&
      !current.some((entry) => entry.project_id === project.project_id)
    ) {
      selected.set([...current, project]);
    }
  }

  async function refreshProjects() {
    if (disposed || projectRequest) return;
    const controller = new AbortController();
    projectRequest = controller;
    projectBusy.set(true);
    try {
      const next = await listProjects(controller.signal);
      if (projectRequest !== controller) return;
      projects.set(next);
      if (registryStale()) projectNotice.set("");
      registryStale.set(false);
    } catch {
      if (projectRequest !== controller) return;
      registryStale.set(true);
      projectNotice.set("Couldn’t load Projects. Reload the list or chat without a selection.");
    } finally {
      if (projectRequest === controller) {
        projectRequest = undefined;
        projectBusy.set(false);
      }
    }
  }

  const missingRecent = signal<string | null>(null);

  async function addProject(
    input?: { path: string; recentId: string } | { url: string; destination: string },
  ) {
    if (disposed || projectRequest) return;
    const controller = new AbortController();
    projectRequest = controller;
    projectBusy.set(true);
    projectNotice.set("");
    try {
      const choice = input
        ? { status: "selected" as const, path: "path" in input ? input.path : input.destination }
        : await chooseProjectFolder();
      if (projectRequest !== controller || choice.status === "cancelled") return;
      if (choice.status !== "selected") {
        projectNotice.set(
          choice.status === "not_local"
            ? "Choose a local folder to add a Project."
            : choice.status === "busy"
              ? "A folder chooser is already open."
              : "Couldn’t open the folder chooser. Try Add Project again.",
        );
        return;
      }
      const cloning = input && "url" in input;
      projectNotice.set(cloning ? "Cloning repository…" : "Opening Project…");
      const result = cloning
        ? await cloneProject(input.url, input.destination, controller.signal)
        : await registerProject(choice.path, controller.signal);
      if (projectRequest !== controller) return;
      if ("project" in result) {
        const record = result.project;
        const known = projects();
        projects.set(
          known.some((entry) => entry.project_id === record.project_id)
            ? known.map((entry) => (entry.project_id === record.project_id ? record : entry))
            : [...known, record],
        );
        projectNotice.set(
          result.existing ? `${record.name} is already registered.` : `Added ${record.name}.`,
        );
        missingRecent.set(null);
        return record;
      } else {
        if (result.code === "invalid_checkout" && input && "recentId" in input)
          missingRecent.set(input.recentId);
        projectNotice.set(
          result.code === "destination_exists"
            ? "A folder with this repository name already exists. Choose another destination."
            : result.code === "clone_failed"
              ? "Couldn’t clone the repository. Check the URL and access, then try again."
              : result.code === "invalid_checkout"
                ? "Not a readable Git checkout with a commit. Choose another folder."
                : result.code === "invalid_request"
                  ? "The Host needs an absolute local folder. Choose another folder."
                  : "Project storage is unavailable. Try Add Project again.",
        );
      }
    } catch {
      if (projectRequest === controller) {
        registryStale.set(true);
        projectNotice.set("Couldn’t confirm registration. Reload Projects before trying again.");
      }
    } finally {
      if (projectRequest === controller) {
        projectRequest = undefined;
        projectBusy.set(false);
      }
    }
  }

  cleanup(() => {
    disposed = true;
    const pendingProject = projectRequest;
    projectRequest = undefined;
    pendingProject?.abort();
  });
  void refreshProjects();
  return {
    projects,
    selected,
    projectBusy,
    registryStale,
    projectNotice,
    selectedIds,
    isAvailable,
    changeScope,
    addProject,
    missingRecent,
    refreshProjects,
  };
}
