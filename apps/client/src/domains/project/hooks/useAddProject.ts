import { signal } from "nsh";
import { chooseProjectFolder } from "../project-picker";
import type { Project } from "../projects-api";
import type { useCaptainProjects } from "./useCaptainProjects";

export function useAddProject(
  registry: ReturnType<typeof useCaptainProjects>,
  opened: (project: Project, replacing?: string) => void,
) {
  const showClone = signal(false);
  const url = signal("");
  const destination = signal("");
  const choosing = signal(false);
  const folderError = signal("");
  const busy = () => choosing() || registry.projectBusy();

  async function open(input?: Parameters<typeof registry.addProject>[0], replacing?: string) {
    if (busy()) return;
    folderError.set("");
    const project = await registry.addProject(input);
    if (!project) return;
    showClone.set(false);
    url.set("");
    opened(project, replacing);
  }

  async function browse(recent?: Project) {
    if (busy()) return;
    folderError.set("");
    choosing.set(true);
    const choice = await chooseProjectFolder();
    choosing.set(false);
    if (choice.status === "selected") {
      if (recent) await open({ path: choice.path, recentId: recent.project_id }, recent.project_id);
      else destination.set(choice.path);
    } else if (choice.status !== "cancelled") folderError.set("Couldn’t open a local folder.");
  }

  const canClone = () =>
    /^(https|ssh):\/\//.test(url().trim()) && destination().trim().startsWith("/");
  return {
    showClone,
    url,
    destination,
    busy,
    folderError,
    canClone,
    browse,
    open,
    clone: () =>
      canClone() ? open({ url: url().trim(), destination: destination().trim() }) : undefined,
  };
}
