import { FiArrowLeft, FiFileText } from "solid-icons/fi";
import { createMemo, Show } from "solid-js";

import { Markdown } from "~/domains/chat/components/markdown";
import { BuildModeSplitButton } from "~/domains/workspace/components/build-mode-split-button";
import { activeWorkspace } from "~/domains/workspace/stores/workspace-store";

import { activateTab, CHAT_TAB_ID } from "../stores/tabs-store";

/** Virtual `Plan.md` tab rendering the Mission's full Markdown specification. */
export const SpecViewer = () => {
  const mission = createMemo(() => {
    const active = activeWorkspace();
    return active.type === "mission" ? active.mission : null;
  });

  const specText = createMemo(() => {
    const current = mission();
    if (current === null) {
      return "";
    }
    if (current.approval?.kind === "approve_build") {
      return current.approval.specSummary;
    }
    return current.specSummary ?? "";
  });

  const isBuildGateOpen = createMemo(() => mission()?.approval?.kind === "approve_build");

  return (
    <div class="bg-background flex h-full min-h-0 flex-col" data-testid="spec-viewer">
      <header class="border-border bg-card/85 sticky top-0 z-10 flex items-center justify-between gap-3 border-b px-4 py-2.5 backdrop-blur-sm">
        <div class="flex min-w-0 items-center gap-2.5">
          <button
            class="border-border text-muted-foreground hover:bg-accent hover:text-foreground inline-flex cursor-pointer items-center gap-1 rounded-md border px-2 py-1 text-xs transition-colors"
            onClick={() => activateTab(CHAT_TAB_ID)}
            type="button"
          >
            <FiArrowLeft aria-hidden="true" size={12} />
            Chat
          </button>
          <span class="text-muted-foreground inline-flex shrink-0 items-center gap-1.5 text-xs font-medium">
            <FiFileText aria-hidden="true" size={13} />
            <span class="text-foreground font-semibold">Plan.md</span>
          </span>
          <Show when={mission()?.branch}>
            {(branch) => (
              <span class="border-border bg-secondary text-muted-foreground truncate rounded border px-1.5 py-0.5 font-mono text-[10.5px]">
                {branch()}
              </span>
            )}
          </Show>
          <span class="text-muted-foreground text-[11px]">ADE Spec</span>
        </div>
        <Show when={mission()}>
          {(current) => (
            <Show when={isBuildGateOpen()}>
              <BuildModeSplitButton missionId={current().id} />
            </Show>
          )}
        </Show>
      </header>
      <div class="min-h-0 flex-1 overflow-y-auto px-6 py-6">
        <div class="mx-auto w-full max-w-[760px]">
          <Show
            fallback={
              <p class="text-muted-foreground text-sm">
                No specification recorded for this Mission yet.
              </p>
            }
            when={specText().trim().length > 0}
          >
            <Markdown text={specText()} />
          </Show>
        </div>
      </div>
    </div>
  );
};
