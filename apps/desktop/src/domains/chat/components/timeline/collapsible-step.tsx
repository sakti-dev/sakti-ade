import type { JSX } from "@solidjs/web";
import { TbOutlineChevronRight } from "solid-icons/tb";
import { type Component, Show } from "solid-js";

import { cn } from "~/shared/lib/cn";

export interface CollapsibleStepProps {
  children: JSX.Element;
  expanded: boolean;
  label: JSX.Element;
  onToggle: () => void;
}

/**
 * A collapsible step body: a clickable header (label + rotating chevron) and a
 * grid-animated (0fr ↔ 1fr) content region. Shared by ThinkingStep and
 * ExploreStep so both share the same look-and-feel and auto-collapse behavior.
 */
export const CollapsibleStep: Component<CollapsibleStepProps> = (props) => {
  return (
    <div data-component="collapsible-step">
      <button
        class="text-muted-foreground flex cursor-pointer items-center gap-1 pb-1 text-left"
        data-slot="collapsible-trigger"
        onClick={props.onToggle}
        type="button"
      >
        <span class="flex-1">{props.label}</span>
        <span
          class={cn(
            "inline-flex transition-transform duration-150",
            props.expanded && "rotate-90"
          )}
          data-slot="collapsible-chevron"
        >
          <TbOutlineChevronRight size={14} />
        </span>
      </button>
      <div
        class="grid transition-[grid-template-rows] duration-200 ease-in-out"
        data-slot="collapsible-content"
        style={{ "grid-template-rows": props.expanded ? "1fr" : "0fr" }}
      >
        <div class="min-h-0 overflow-hidden">
          <Show when={props.expanded}>{props.children}</Show>
        </div>
      </div>
    </div>
  );
};
