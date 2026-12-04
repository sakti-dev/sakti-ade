import { For } from "solid-js";

import { cn } from "~/shared/lib/cn";

import {
  activeProjectId,
  projects,
  setActiveProjectId,
} from "../stores/project-store";

export const ProjectDock = () => (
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
  </nav>
);
