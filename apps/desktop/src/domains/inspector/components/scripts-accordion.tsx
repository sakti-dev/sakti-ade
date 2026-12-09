import { FiChevronRight, FiPlay, FiRotateCw, FiSquare } from "solid-icons/fi";
import { createEffect, createMemo, createSignal, For, Show } from "solid-js";

import {
  refreshScripts,
  restartScript,
  scriptRuntimeState,
  scriptsForWorkspace,
  startScript,
  stopScript,
} from "~/domains/tabs/stores/scripts-store";
import { openScriptTerminal } from "~/domains/terminal/stores/terminal-store";
import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import { cn } from "~/shared/lib/cn";

/**
 * Collapsible **Scripts** accordion pinned at the bottom of the right
 * Inspector (visible in both Files and Context panes). Expanded by default so
 * users can see and control `.agents/scripts.json` background processes.
 */
export const ScriptsAccordion = () => {
  const [expanded, setExpanded] = createSignal(true);
  const workspaceId = createMemo(() => activeContextKey());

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

  return (
    <Show when={scripts().length > 0}>
      <section
        aria-label="Scripts"
        class="border-border bg-card shrink-0 border-t"
      >
        <button
          aria-expanded={expanded() ? "true" : "false"}
          class="hover:bg-foreground/[0.03] flex w-full cursor-pointer items-center gap-1.5 px-3 py-2 text-left transition-colors"
          onClick={() => setExpanded((prev) => !prev)}
          type="button"
        >
          <span
            aria-hidden="true"
            class={cn(
              "text-muted-foreground inline-flex shrink-0 transition-transform duration-150",
              expanded() && "rotate-90"
            )}
          >
            <FiChevronRight size={12} />
          </span>
          <span class="text-muted-foreground text-[11px] font-semibold tracking-wider uppercase">
            Scripts
          </span>
          <span class="ml-auto flex items-center">
            <Show
              fallback={
                <span class="text-muted-foreground text-[10px] tabular-nums">
                  {scripts().length}
                </span>
              }
              when={runningCount() > 0}
            >
              <span class="border-success/25 bg-success/10 text-success inline-flex items-center gap-1.5 rounded-full border px-1.5 py-0.5 text-[10px] leading-none font-medium tabular-nums">
                <span
                  aria-hidden="true"
                  class="bg-success inline-block h-1.5 w-1.5 animate-pulse rounded-full shadow-[0_0_0_2px_rgba(34,197,94,0.2)]"
                />
                {runningCount()} running
              </span>
            </Show>
          </span>
        </button>

        <Show when={expanded()}>
          <div class="max-h-44 space-y-0.5 overflow-y-auto px-2 pb-2">
            <For each={scripts()}>
              {(script) => {
                const runtime = () =>
                  scriptRuntimeState(workspaceId(), script.name);
                const state = () => runtime()?.state ?? "idle";
                const isRunning = () => state() === "running";
                const exitCode = () => runtime()?.exitCode;

                return (
                  <div
                    class={cn(
                      "group flex h-7 items-center gap-2 rounded-md border px-2 pr-1.5 transition-colors",
                      isRunning()
                        ? "border-success/20 bg-success/[0.06] hover:bg-success/[0.09]"
                        : "hover:bg-foreground/[0.04] border-transparent"
                    )}
                    data-running={isRunning() ? "true" : "false"}
                  >
                    <button
                      class="flex min-w-0 flex-1 cursor-pointer items-center gap-2 text-left"
                      onClick={() => {
                        void openScriptTerminal(
                          workspaceId(),
                          script.name,
                          () => startScript(workspaceId(), script.name)
                        );
                      }}
                      title={`Open ${script.name} terminal (${script.command})`}
                      type="button"
                    >
                      <span
                        aria-hidden="true"
                        class={cn(
                          "inline-block h-1.5 w-1.5 shrink-0 rounded-full",
                          isRunning()
                            ? "bg-success animate-pulse shadow-[0_0_0_2px_rgba(34,197,94,0.2)]"
                            : state() === "exited" && exitCode() !== 0
                              ? "bg-destructive"
                              : "bg-muted-foreground/40"
                        )}
                      />
                      <span class="text-foreground shrink-0 font-mono text-[11.5px] font-medium">
                        {script.name}
                      </span>
                      <span class="text-muted-foreground min-w-0 flex-1 truncate font-mono text-[10.5px]">
                        {script.command}
                      </span>
                      <Show
                        when={state() === "exited" && exitCode() !== undefined}
                      >
                        <span
                          class={cn(
                            "shrink-0 rounded px-1 py-px text-[10px] leading-tight font-medium tabular-nums",
                            exitCode() === 0
                              ? "border-success/25 bg-success/10 text-success border"
                              : "border-destructive/25 bg-destructive/10 text-destructive border"
                          )}
                        >
                          {exitCode() === 0 ? "Passed" : `Exit ${exitCode()}`}
                        </span>
                      </Show>
                    </button>

                    <div class="flex shrink-0 items-center gap-0.5">
                      <Show
                        fallback={
                          <button
                            aria-label={`Run ${script.name}`}
                            class="text-muted-foreground group-hover:bg-foreground/[0.07] group-hover:text-foreground hover:bg-foreground/[0.1] hover:text-foreground inline-flex h-5 w-5 cursor-pointer items-center justify-center rounded transition-colors"
                            onClick={() => {
                              void startScript(workspaceId(), script.name);
                            }}
                            title={`Run ${script.name}`}
                            type="button"
                          >
                            <FiPlay size={10} />
                          </button>
                        }
                        when={isRunning()}
                      >
                        <button
                          aria-label={`Restart ${script.name}`}
                          class="text-muted-foreground hover:bg-foreground/[0.08] hover:text-foreground inline-flex h-5 w-5 cursor-pointer items-center justify-center rounded transition-colors"
                          onClick={() => {
                            void restartScript(workspaceId(), script.name);
                          }}
                          title={`Restart ${script.name}`}
                          type="button"
                        >
                          <FiRotateCw size={10} />
                        </button>
                        <button
                          aria-label={`Stop ${script.name}`}
                          class="text-muted-foreground hover:bg-destructive/15 hover:text-destructive inline-flex h-5 w-5 cursor-pointer items-center justify-center rounded transition-colors"
                          onClick={() => {
                            void stopScript(workspaceId(), script.name);
                          }}
                          title={`Stop ${script.name}`}
                          type="button"
                        >
                          <FiSquare size={9} />
                        </button>
                      </Show>
                    </div>
                  </div>
                );
              }}
            </For>
          </div>
        </Show>
      </section>
    </Show>
  );
};
