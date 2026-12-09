import { animateIn, animateOut } from "@ui-sdk/core";
import { createEffect, createSignal, onCleanup, Show } from "solid-js";
import type { ParentComponent } from "solid-js";

import { cn } from "~/shared/lib/cn";

export type PopoverPosition = Record<string, string>;

/**
 * Aligns popover top to anchor top by default; flips to bottom-aligned
 * when there is not enough viewport space below.
 */
export const computePopoverPosition = (
  rect: DOMRect,
  estimatedHeight = 190,
  margin = 8
): PopoverPosition => {
  if (rect.top + estimatedHeight <= window.innerHeight - margin) {
    return { top: `${Math.max(margin, rect.top)}px` };
  }
  return { bottom: `${Math.max(margin, window.innerHeight - rect.bottom)}px` };
};

export interface PopoverProps {
  open: boolean;
  class?: string;
}

/**
 * Compound Popover root container following solid-ui conventions.
 */
export const Popover: ParentComponent<PopoverProps> = (props) => (
  <div class={cn("relative inline-block", props.class)}>{props.children}</div>
);

export type PopoverSide = "right" | "bottom" | "top";

const SIDE_TRANSITION_CLASSES: Record<PopoverSide, string> = {
  right:
    "data-[starting-style]:opacity-0 data-[starting-style]:-translate-x-1.5 data-[ending-style]:opacity-0 data-[ending-style]:-translate-x-1.5",
  bottom:
    "data-[starting-style]:opacity-0 data-[starting-style]:-translate-y-1.5 data-[ending-style]:opacity-0 data-[ending-style]:-translate-y-1.5",
  top: "data-[starting-style]:opacity-0 data-[starting-style]:translate-y-1.5 data-[ending-style]:opacity-0 data-[ending-style]:translate-y-1.5",
};

export interface PopoverContentProps {
  open: boolean;
  side?: PopoverSide;
  class?: string;
  role?: "tooltip" | "dialog" | "region";
  style?: Record<string, string | undefined>;
  "aria-label"?: string;
  onMouseEnter?: () => void;
  onMouseLeave?: () => void;
}

/**
 * Floating Popover content surface matching DESIGN.md elevated tokens.
 */
export const PopoverContent: ParentComponent<PopoverContentProps> = (props) => {
  const [mounted, setMounted] = createSignal(props.open);
  let panelEl: HTMLDivElement | undefined;
  let stopAnim: (() => void) | undefined;

  createEffect(
    () => props.open,
    (isOpen) => {
      stopAnim?.();
      stopAnim = undefined;

      if (isOpen) {
        setMounted(true);
        queueMicrotask(() => {
          if (panelEl && props.open) {
            stopAnim = animateIn(panelEl);
          }
        });
        return;
      }

      if (panelEl && mounted() && typeof panelEl.getAnimations === "function") {
        stopAnim = animateOut(panelEl, () => {
          setMounted(false);
        });
      } else {
        setMounted(false);
      }
    }
  );

  onCleanup(() => {
    stopAnim?.();
  });

  return (
    <Show when={mounted()}>
      <div
        aria-label={props["aria-label"]}
        class={cn(
          "border-input bg-popover text-popover-foreground z-50 rounded-lg border p-3 shadow-[0_12px_32px_rgba(0,0,0,0.5)] transition-all duration-150 ease-out",
          SIDE_TRANSITION_CLASSES[props.side ?? "bottom"],
          props.class
        )}
        ref={(el) => {
          panelEl = el;
        }}
        role={props.role}
        onMouseEnter={() => props.onMouseEnter?.()}
        onMouseLeave={() => props.onMouseLeave?.()}
        style={props.style}
      >
        {props.children}
      </div>
    </Show>
  );
};
