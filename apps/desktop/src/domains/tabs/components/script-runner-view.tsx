import { createMemo, Show } from "solid-js";

import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import { cn } from "~/shared/lib/cn";

import {
  restartScript,
  scriptRuntimeState,
  startScript,
  stopScript,
} from "../stores/scripts-store";

const STATE_LABELS: Record<string, string> = {
  exited: "Exited",
  idle: "Stopped",
  running: "Running",
};

/**
 * Dedicated script runner tab: live streamed output plus Start / Stop /
 * Restart controls for one named script of the active workspace.
 */
export const ScriptRunnerView = (props: { scriptName: string }) => {
  const workspaceId = createMemo(() => activeContextKey());
  const runtime = () =>
    scriptRuntimeState(workspaceId(), props.scriptName) ?? {
      output: "",
      state: "idle" as const,
    };

  return (
    <section
      aria-label={`Script runner: ${props.scriptName}`}
      class="flex h-full min-h-0 flex-col"
    >
      <header class="border-border flex h-9 shrink-0 items-center gap-2 border-b px-3">
        <span class="text-foreground font-mono text-xs font-medium">
          {props.scriptName}
        </span>
        <span
          class={cn(
            "inline-block h-1.5 w-1.5 rounded-full",
            runtime().state === "running"
              ? "bg-success"
              : "bg-muted-foreground/40"
          )}
          data-testid="runner-state-dot"
        />
        <span class="text-muted-foreground text-[11px]">
          {STATE_LABELS[runtime().state] ?? runtime().state}
          <Show when={runtime().exitCode !== undefined}>
            {" "}
            · exit {runtime().exitCode}
          </Show>
        </span>
        <div class="ml-auto flex items-center gap-1">
          <button
            aria-label={`Start ${props.scriptName}`}
            class="text-muted-foreground hover:bg-accent hover:text-foreground rounded px-2 py-0.5 text-[11px] transition-colors"
            onClick={() => void startScript(workspaceId(), props.scriptName)}
            type="button"
          >
            Start
          </button>
          <button
            aria-label={`Stop ${props.scriptName}`}
            class="text-muted-foreground hover:bg-accent hover:text-foreground rounded px-2 py-0.5 text-[11px] transition-colors"
            onClick={() => void stopScript(workspaceId(), props.scriptName)}
            type="button"
          >
            Stop
          </button>
          <button
            aria-label={`Restart ${props.scriptName}`}
            class="text-muted-foreground hover:bg-accent hover:text-foreground rounded px-2 py-0.5 text-[11px] transition-colors"
            onClick={() => void restartScript(workspaceId(), props.scriptName)}
            type="button"
          >
            Restart
          </button>
        </div>
      </header>
      <div class="bg-muted/30 min-h-0 flex-1 overflow-auto p-3">
        <Show
          fallback={
            <p class="text-muted-foreground text-xs">
              No output yet — press Start to run this script in the workspace
              directory.
            </p>
          }
          when={runtime().output.length > 0}
        >
          <pre
            aria-label={`${props.scriptName} output`}
            class="text-muted-foreground font-mono text-[11px] leading-relaxed whitespace-pre-wrap"
          >
            {runtime().output}
          </pre>
        </Show>
      </div>
    </section>
  );
};
