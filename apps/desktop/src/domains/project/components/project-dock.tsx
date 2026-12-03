import { For } from "solid-js";

import { cn } from "../../../shared/lib/cn";
import {
  activeProjectId,
  projects,
  setActiveProjectId,
} from "../stores/project-store";

export const ProjectDock = () => (
  <nav
    aria-label="Projects"
    class="flex items-center justify-center gap-1.5 border-t border-[#27272c] px-3 py-2"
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
                ? "border-[#34343b] bg-[#222226] text-[#ececef]"
                : "border-transparent bg-transparent text-[#9ca3af] hover:bg-[#2a2a2f] hover:text-[#ececef]"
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
