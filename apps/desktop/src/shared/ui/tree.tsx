import { FiChevronRight, FiFile, FiFolder } from "solid-icons/fi";
import { For, Show } from "solid-js";
import type { Element, ParentComponent } from "solid-js";

import { cn } from "~/shared/lib/cn";

/**
 * Accessible tree container following solid-ui conventions.
 */
export const Tree: ParentComponent<{
  class?: string;
  "aria-label"?: string;
}> = (props) => (
  <ul
    aria-label={props["aria-label"]}
    class={cn("space-y-0.5", props.class)}
    role="tree"
  >
    {props.children}
  </ul>
);

/**
 * Tree item row supporting depth indentation, folder expand/collapse, and icons.
 */
export const TreeItem = (props: {
  label: string;
  depth?: number;
  kind?: "file" | "folder";
  expanded?: boolean;
  onSelect?: () => void;
  /** Trailing decoration (git status flag, change count); never labelled. */
  meta?: Element;
  class?: string;
}) => {
  const expandedAttr = () => {
    if (props.kind !== "folder") {
      return;
    }
    return props.expanded ? "true" : "false";
  };

  const guideLevels = () =>
    Array.from({ length: props.depth ?? 0 }, (_, i) => i);

  return (
    <li
      aria-expanded={expandedAttr()}
      aria-label={props.label}
      class="relative"
      role="treeitem"
    >
      <For each={guideLevels()}>
        {(level) => (
          <span
            aria-hidden="true"
            class="bg-border pointer-events-none absolute top-0 bottom-0 w-px"
            style={{ left: `${level * 14 + 13}px` }}
          />
        )}
      </For>
      <button
        class={cn(
          "hover:bg-secondary text-foreground flex w-full items-center gap-1.5 truncate rounded-sm px-2 py-1 text-left text-xs transition-colors",
          props.class
        )}
        onClick={() => props.onSelect?.()}
        style={{ "padding-left": `${(props.depth ?? 0) * 14 + 8}px` }}
        type="button"
      >
        <Show when={props.kind === "folder"}>
          <span
            aria-hidden="true"
            class={cn(
              "text-muted-foreground inline-flex shrink-0 transition-transform",
              props.expanded && "rotate-90"
            )}
          >
            <FiChevronRight size={11} />
          </span>
        </Show>
        <span
          aria-hidden="true"
          class="text-muted-foreground inline-flex shrink-0"
        >
          {props.kind === "folder" ? (
            <FiFolder size={13} />
          ) : (
            <FiFile size={13} />
          )}
        </span>
        <span class="truncate">{props.label}</span>
        <Show when={props.meta}>
          <span aria-hidden="true" class="ml-auto shrink-0 pl-1">
            {props.meta}
          </span>
        </Show>
      </button>
    </li>
  );
};
