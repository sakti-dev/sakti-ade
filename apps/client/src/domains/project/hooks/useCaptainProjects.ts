import { cleanup, signal } from "nsh";
import { chooseProjectFolder } from "~/domains/project/project-picker";
import {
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

  async function addProject() {
    if (disposed || projectRequest) return;
    const controller = new AbortController();
    projectRequest = controller;
    projectBusy.set(true);
    projectNotice.set("");
    try {
      const choice = await chooseProjectFolder();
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
      projectNotice.set("Registering Project…");
      const result = await registerProject(choice.path, controller.signal);
      if (projectRequest !== controller) return;
      if ("project" in result) {
        const record = result.project;
        projects.set([
          ...projects().filter((entry) => entry.project_id !== record.project_id),
          record,
        ]);
        projectNotice.set(
          result.existing ? `${record.name} is already registered.` : `Added ${record.name}.`,
        );
      } else {
        projectNotice.set(
          result.code === "invalid_checkout"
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
    refreshProjects,
  };
}
