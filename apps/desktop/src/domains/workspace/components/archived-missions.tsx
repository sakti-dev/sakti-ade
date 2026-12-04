import { FiArchive, FiChevronRight } from "solid-icons/fi";
import { createSignal, For, Show } from "solid-js";

import { cn } from "~/shared/lib/cn";
import { createMachine } from "~/shared/lib/state-machine";
import { computePopoverPosition, PopoverContent } from "~/shared/ui/popover";
import type { PopoverPosition } from "~/shared/ui/popover";

import {
  archivedMissions,
  MISSION_STATUS_LABELS,
} from "../stores/workspace-store";
import type { Mission } from "../stores/workspace-store";

export const ArchivedMissions = () => {
  const [open, setOpen] = createSignal(false);
  const popover = createMachine<
    "closed" | "open",
    { mission: Mission | null; pos: PopoverPosition },
    { type: "OPEN"; mission: Mission; pos: PopoverPosition } | { type: "CLOSE" }
  >({
    initial: "closed",
    initialValue: { mission: null, pos: {} },
    states: {
      closed: {
        on: {
          OPEN: (event) => ({
            state: "open",
            value: { mission: event.mission, pos: event.pos },
          }),
        },
      },
      open: {
        on: {
          OPEN: (event) => ({
            state: "open",
            value: { mission: event.mission, pos: event.pos },
          }),
          CLOSE: () => "closed",
        },
      },
    },
  });

  const handleHover = (
    mission: Mission | null,
    event?: MouseEvent | FocusEvent
  ) => {
    if (mission && event) {
      const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
      popover.send({
        type: "OPEN",
        mission,
        pos: computePopoverPosition(rect),
      });
    } else {
      popover.send({ type: "CLOSE" });
    }
  };

  return (
    <section
      aria-label="Archived missions"
      class="border-border border-t px-2 py-1.5"
    >
      <button
        aria-expanded={open() ? "true" : "false"}
        class="group text-muted-foreground hover:text-foreground flex w-full items-center justify-between rounded-md px-1.5 py-1 text-xs font-semibold transition-colors"
        onClick={() => setOpen((prev) => !prev)}
        type="button"
      >
        <span class="flex items-center gap-2">
          <span aria-hidden="true" class="inline-flex shrink-0">
            <FiArchive size={13} />
          </span>
          <span>Archived ({archivedMissions().length})</span>
        </span>
        <span
          aria-hidden="true"
          class={cn(
            "text-muted-foreground inline-flex opacity-0 transition-all group-hover:opacity-100",
            open() && "rotate-90"
          )}
        >
          <FiChevronRight size={13} />
        </span>
      </button>

      <Show when={open()}>
        <div class="mt-1 flex flex-col gap-0.5">
          <For each={archivedMissions()}>
            {(mission) => (
              <div
                class="text-muted-foreground hover:bg-accent hover:text-foreground flex cursor-default items-center justify-between rounded-md px-2 py-1.5 text-xs transition-colors"
                onMouseEnter={(event) => handleHover(mission, event)}
                onMouseLeave={() => handleHover(null)}
              >
                <span class="truncate">{mission.name}</span>
                <span class="text-muted-foreground ml-2 shrink-0 font-mono text-[10.5px]">
                  {mission.branch}
                </span>
              </div>
            )}
          </For>
        </div>
      </Show>

      <PopoverContent
        class="pointer-events-none fixed left-[238px] flex w-[280px] flex-col gap-2"
        open={popover.state() === "open" && Boolean(popover.value().mission)}
        role="tooltip"
        side="right"
        style={popover.value().pos}
      >
        <Show when={popover.value().mission}>
          {(mission) => (
            <>
              <div class="text-foreground text-[13px] font-semibold">
                {mission().name}
              </div>
              <div class="text-muted-foreground text-xs leading-relaxed">
                {mission().goal}
              </div>
              <div class="border-border grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 border-t pt-2 text-[11.5px]">
                <span class="text-muted-foreground">Worktree</span>
                <span class="text-foreground font-mono">
                  {mission().branch}
                </span>
                <span class="text-muted-foreground">Status</span>
                <span class="text-foreground">
                  {MISSION_STATUS_LABELS[mission().status]} (Archived)
                </span>
              </div>
            </>
          )}
        </Show>
      </PopoverContent>
    </section>
  );
};
