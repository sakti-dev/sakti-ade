import { For, Show } from "solid-js";

import { cn } from "../../../shared/lib/cn";
import {
  INSPECTOR_PANES,
  INSPECTOR_PANE_LABELS,
  activePane,
  setActivePane,
} from "../stores/inspector-store";
import type { InspectorPane } from "../stores/inspector-store";
import { ContextView } from "./context-view";
import { FilesPane } from "./files-pane";

export const Inspector = () => (
  <>
    <div
      aria-label="Inspector panes"
      class="flex gap-1 border-b border-[#27272c] px-2 py-1.5"
      role="tablist"
    >
      <For each={INSPECTOR_PANES}>
        {(pane: InspectorPane) => {
          const isActive = () => activePane() === pane;

          return (
            <button
              aria-selected={isActive() ? "true" : "false"}
              class={cn(
                "rounded-md px-2 py-1 text-xs font-medium transition-colors",
                isActive()
                  ? "bg-[#222226] text-[#ececef]"
                  : "text-[#9ca3af] hover:bg-[#222226] hover:text-[#ececef]",
              )}
              onClick={() => setActivePane(pane)}
              role="tab"
              type="button"
            >
              {INSPECTOR_PANE_LABELS[pane]}
            </button>
          );
        }}
      </For>
    </div>
    <div class="flex-1 overflow-y-auto p-3">
      <Show fallback={<ContextView />} when={activePane() === "files"}>
        <FilesPane />
      </Show>
    </div>
  </>
);
