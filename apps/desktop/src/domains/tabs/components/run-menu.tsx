import { FiPlay } from "solid-icons/fi";
import { createEffect, createMemo, createSignal, For, Show } from "solid-js";

import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import { cn } from "~/shared/lib/cn";

import {
  refreshScripts,
  scriptRuntimeState,
  scriptsForWorkspace,
  startScript,
} from "../stores/scripts-store";
import { openScriptTab } from "../stores/tabs-store";

/**
 * Compact Run menu in the center tab bar. Lists `.agents/scripts.json` entries
 * for the active workspace; launching one opens its dedicated runner tab and
 * starts the process.
 */
export const RunMenu = () => {
  const [open, setOpen] = createSignal(false);
  const workspaceId = createMemo(() => activeContextKey());

  // Refresh the script list on mount and whenever the workspace changes.
  createEffect(
    () => workspaceId(),
    (id) => {
      void refreshScripts(id);
    }
  );

  const scripts = createMemo(() => scriptsForWorkspace(workspaceId()));
  const runningCount = createMemo(
    () =>
      scripts().filter(
        (script) =>
          scriptRuntimeState(workspaceId(), script.name)?.state === "running"
      ).length
  );

  const launch = (scriptName: string): void => {
    setOpen(false);
    openScriptTab(scriptName);
    void startScript(workspaceId(), scriptName);
  };

  return (
    <div class="relative self-center">
      <Show when={scripts().length > 0}>
        <button
          aria-expanded={open() ? "true" : "false"}
          aria-haspopup="menu"
          aria-label="Run scripts"
          class={cn(
            "mb-1 ml-1 inline-flex h-[22px] items-center gap-1 rounded px-1.5 text-xs transition-colors",
            open()
              ? "bg-secondary text-foreground"
              : "text-muted-foreground hover:bg-accent hover:text-foreground"
          )}
          onClick={() => setOpen((prev) => !prev)}
          title="Run scripts"
          type="button"
        >
          <FiPlay aria-hidden="true" size={11} />
          Run
          <Show when={runningCount() > 0}>
            <span
              aria-label={`${runningCount()} running`}
              class="bg-success inline-block h-1.5 w-1.5 rounded-full"
            />
          </Show>
        </button>
        <Show when={open()}>
          <div
            aria-label="Run scripts menu"
            class="border-border bg-popover absolute top-full right-0 z-30 mt-1 flex min-w-48 flex-col gap-0.5 rounded-md border p-1 shadow-lg"
            role="menu"
          >
            <For each={scripts()}>
              {(script) => {
                const state = () =>
                  scriptRuntimeState(workspaceId(), script.name)?.state;
                return (
                  <button
                    class="hover:bg-accent hover:text-foreground flex w-full items-center gap-2 rounded px-2 py-1 text-left text-xs transition-colors"
                    onClick={() => launch(script.name)}
                    role="menuitem"
                  >
                    <span
                      aria-hidden="true"
                      class={cn(
                        "inline-block h-1.5 w-1.5 shrink-0 rounded-full",
                        state() === "running" ? "bg-success" : "bg-border"
                      )}
                    />
                    <span class="truncate font-mono">{script.name}</span>
                    <span class="text-muted-foreground truncate text-[10px]">
                      {script.command}
                    </span>
                  </button>
                );
              }}
            </For>
          </div>
        </Show>
      </Show>
    </div>
  );
};
