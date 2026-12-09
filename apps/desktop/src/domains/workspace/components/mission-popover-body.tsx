import type { JSX } from "@solidjs/web";
import { onCleanup, Show } from "solid-js";

import { Markdown } from "~/domains/chat/components/markdown";

import { MISSION_STATUS_LABELS } from "../stores/workspace-store";
import type { Mission } from "../stores/workspace-store";

const SCROLL_SLOT = "mission-popover-scroll";

/** Anchor-relative height budget used to flip the popover above/below. */
export const MISSION_POPOVER_ESTIMATED_HEIGHT = 420;

/** Grace period that lets the pointer travel from a row onto its popover. */
const POPOVER_CLOSE_DELAY_MS = 200;

/**
 * Delays closing so moving from the mission row across the gap onto the
 * popover keeps it open; entering the popover (or another row) cancels it.
 */
export const createDelayedClose = (
  close: () => void,
  delayMs = POPOVER_CLOSE_DELAY_MS
): { cancel: () => void; schedule: () => void } => {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const cancel = (): void => {
    if (timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
  };
  const schedule = (): void => {
    cancel();
    timer = setTimeout(() => {
      timer = undefined;
      close();
    }, delayMs);
  };
  onCleanup(cancel);
  return { cancel, schedule };
};

/** Shared hover-card content: name, scrollable Markdown goal, and meta grid. */
export const MissionPopoverBody = (props: {
  mission: Mission;
  statusSuffix?: string;
  showChanges?: boolean;
}): JSX.Element => (
  <>
    <div class="text-foreground text-[13px] font-semibold">
      {props.mission.name}
    </div>
    <Show when={props.mission.goal}>
      {(goal) => (
        <div
          class="mission-popover-scroll max-h-[min(40vh,260px)] overflow-y-auto pr-1"
          data-slot={SCROLL_SLOT}
        >
          <Markdown class="markdown-compact text-muted-foreground" text={goal()} />
        </div>
      )}
    </Show>
    <div class="border-border grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 border-t pt-2 text-[11.5px]">
      <span class="text-muted-foreground">Worktree</span>
      <span class="text-foreground font-mono">{props.mission.branch}</span>
      <span class="text-muted-foreground">Status</span>
      <span class="text-foreground">
        {MISSION_STATUS_LABELS[props.mission.status]}
        {props.statusSuffix ?? ""}
      </span>
      <Show when={props.showChanges}>
        <span class="text-muted-foreground">Changes</span>
        <span class="text-foreground font-mono">—</span>
        <span class="text-muted-foreground">Updated</span>
        <span class="text-foreground">Just now</span>
      </Show>
    </div>
  </>
);
