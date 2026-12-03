import { createSignal, For, Show } from "solid-js";

import { archivedMissions } from "../stores/workspace-store";

export const ArchivedMissions = () => {
  const [open, setOpen] = createSignal(false);

  return (
    <section
      aria-label="Archived missions"
      class="border-t border-[#27272c] px-2 py-1.5"
    >
      <button
        aria-expanded={open() ? "true" : "false"}
        class="flex w-full items-center justify-between rounded-md px-2 py-1.5 text-[11px] font-medium text-[#9ca3af] transition-colors hover:bg-[#2a2a2f] hover:text-[#a1a1aa]"
        onClick={() => setOpen((prev) => !prev)}
        type="button"
      >
        <span>Archived ({archivedMissions().length})</span>
        <span aria-hidden="true">{open() ? "⌄" : "›"}</span>
      </button>

      <Show when={open()}>
        <div class="mt-1 flex flex-col gap-0.5">
          <For each={archivedMissions()}>
            {(mission) => (
              <div
                class="flex items-center justify-between rounded-md px-2 py-1.5 text-xs text-[#9ca3af] hover:bg-[#2a2a2f] hover:text-[#a1a1aa]"
                title={mission.goal}
              >
                <span class="truncate">{mission.name}</span>
                <span class="ml-2 shrink-0 font-mono text-[10.5px] text-[#9ca3af]">
                  {mission.branch}
                </span>
              </div>
            )}
          </For>
        </div>
      </Show>
    </section>
  );
};
