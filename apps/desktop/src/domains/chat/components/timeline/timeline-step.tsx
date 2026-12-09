import { type Component, Show } from "solid-js";
import type { JSX } from "@solidjs/web";
import { cn } from "~/shared/lib/cn";

export interface TimelineStepProps {
  children: JSX.Element;
  class?: string;
  icon: JSX.Element;
  isLast: boolean;
  size?: "default" | "compact";
}

/**
 * One row of the chain-of-thought stepper: an icon column (with a vertical
 * connector line to the next step, unless this is the last step) and a content
 * column.
 */
export const TimelineStep: Component<TimelineStepProps> = (props) => {
  const compact = () => props.size === "compact";
  return (
    <div
      class={cn("flex gap-2", compact() ? "text-xs" : "text-sm", props.class)}
      data-component="timeline-step"
    >
      <div class="relative flex flex-col items-center">
        <div class="flex h-4 w-4 shrink-0 items-center justify-center text-muted-foreground">
          {props.icon}
        </div>
        <Show when={!props.isLast}>
          <div class="w-px flex-1 bg-border" data-slot="timeline-connector" />
        </Show>
      </div>
      <div class={cn("min-w-0 flex-1", compact() ? "pb-1.5" : "pb-3")}>
        {props.children}
      </div>
    </div>
  );
};
