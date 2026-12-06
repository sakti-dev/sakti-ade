import { FiPlus } from "solid-icons/fi";
import { For, Show } from "solid-js";

import { cn } from "~/shared/lib/cn";
import { pickFolder } from "~/shared/lib/desktop-bridge";

import { addProjectFromFolder } from "../lib/runtime-sync";
import {
  activeProjectId,
  projects,
  setActiveProjectId,
} from "../stores/project-store";

/** Folder picker → POST /projects → switch to the new project's Plan. */
const handleAddProject = async (): Promise<void> => {
  const folder = await pickFolder();
  if (folder === null) {
    return;
  }
  const created = await addProjectFromFolder(folder);
  if (created !== null) {
    setActiveProjectId(created.id);
  }
};

export const ProjectDock = () => {
  return (
    <nav
      aria-label="Projects"
      class="border-border flex items-center justify-center gap-1.5 border-t px-3 py-2"
    >
      <For each={projects()}>
        {(project) => {
          const isActive = () => activeProjectId() === project.id;

          return (
            <button
              aria-label={project.name}
              aria-pressed={isActive() ? "true" : "false"}
              class={cn(
                "flex h-7 min-w-7 items-center justify-center rounded-md border px-2 text-[11px] font-medium transition-colors",
                isActive()
                  ? "border-input bg-secondary text-foreground"
                  : "text-muted-foreground hover:bg-accent hover:text-foreground border-transparent bg-transparent"
              )}
              onClick={() => setActiveProjectId(project.id)}
              title={project.name}
              type="button"
            >
              {project.initials}
            </button>
          );
        }}
      </For>
      <button
        aria-label="Add project"
        class={cn(
          "text-muted-foreground hover:bg-accent hover:text-foreground",
          "flex h-7 w-7 items-center justify-center rounded-md border border-transparent",
          "bg-transparent text-sm transition-colors"
        )}
        onClick={() => {
          handleAddProject();
        }}
        title="Add project folder"
        type="button"
      >
        <FiPlus aria-hidden="true" size={14} />
      </button>
      <Show when={projects().length === 0}>
        <span class="text-muted-foreground px-1 text-[11px]">
          No projects yet
        </span>
      </Show>
    </nav>
  );
};
