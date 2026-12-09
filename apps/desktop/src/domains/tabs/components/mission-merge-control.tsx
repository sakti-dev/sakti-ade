import { Menu, MenuContent, MenuItem, MenuTrigger } from "@ui-sdk/solid/menu";
import { FiArchive, FiCheck, FiChevronDown, FiGitMerge } from "solid-icons/fi";
import { createMemo, createSignal, Show } from "solid-js";

import { MarkDoneConfirmDialog } from "~/domains/workspace/components/mark-done-confirm-dialog";
import {
  activeWorkspace,
  archiveMissionOnServer,
  completeMissionMerge,
  isMissionActionPending,
  markMissionDone,
} from "~/domains/workspace/stores/workspace-store";
import { cn } from "~/shared/lib/cn";

/**
 * PR-style merge split control in the 40px top header for `in_review` (and
 * `done`) Missions so merge/mark-done/archive stay reachable from any tab.
 */
export const MissionMergeControl = () => {
  const mission = createMemo(() => {
    const active = activeWorkspace();
    return active.type === "mission" ? active.mission : null;
  });

  const isInReview = createMemo(() => mission()?.status === "in_review");
  const isDone = createMemo(() => mission()?.status === "done");
  const [confirmMarkDoneOpen, setConfirmMarkDoneOpen] = createSignal(false);

  return (
    <Show when={mission()}>
      {(current) => {
        const busy = () => isMissionActionPending(current().id);
        return (
          <Show
            fallback={
              <Show when={isDone()}>
                <button
                  class="border-border text-muted-foreground hover:bg-accent hover:text-foreground mb-1 inline-flex h-[24px] cursor-pointer items-center gap-1 rounded border px-2 text-xs font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-60"
                  data-testid="header-mission-archive"
                  disabled={busy()}
                  onClick={() => void archiveMissionOnServer(current().id)}
                  type="button"
                >
                  <FiArchive aria-hidden="true" size={11} />
                  Archive
                </button>
              </Show>
            }
            when={isInReview()}
          >
            <div
              class="mb-1 inline-flex items-stretch"
              data-testid="header-mission-merge"
            >
              <button
                class={cn(
                  "border-primary bg-primary hover:not-disabled:bg-primary/90 inline-flex h-[24px] cursor-pointer items-center gap-1.5 rounded-l border px-2.5 text-xs font-medium text-white transition-colors disabled:cursor-not-allowed disabled:opacity-60"
                )}
                disabled={busy()}
                onClick={() => void completeMissionMerge(current().id)}
                type="button"
              >
                <FiGitMerge aria-hidden="true" size={11} />
                Complete &amp; Merge
              </button>
              <Menu>
                <MenuTrigger
                  aria-label="More merge actions"
                  class="border-primary bg-primary hover:not-disabled:bg-primary/90 inline-flex h-[24px] cursor-pointer items-center justify-center rounded-r border border-l border-l-white/20 px-1.5 text-white transition-colors disabled:cursor-not-allowed disabled:opacity-60"
                  disabled={busy()}
                >
                  <FiChevronDown aria-hidden="true" size={11} />
                </MenuTrigger>
                <MenuContent
                  align="end"
                  class="border-border bg-popover text-popover-foreground z-40 min-w-44 rounded-md border p-1 shadow-lg outline-none"
                  side="bottom"
                  sideOffset={6}
                >
                  <MenuItem
                    class="data-highlighted:bg-accent flex w-full cursor-pointer items-center gap-2 rounded px-2 py-1.5 text-left text-xs transition-colors outline-none"
                    onSelect={() => void completeMissionMerge(current().id)}
                    value="complete-merge"
                  >
                    <span class="text-primary inline-flex shrink-0">
                      <FiGitMerge aria-hidden="true" size={12} />
                    </span>
                    Complete &amp; Merge
                  </MenuItem>
                  <MenuItem
                    class="data-highlighted:bg-accent flex w-full cursor-pointer items-center gap-2 rounded px-2 py-1.5 text-left text-xs transition-colors outline-none"
                    onSelect={() => setConfirmMarkDoneOpen(true)}
                    value="mark-done"
                  >
                    <span class="text-muted-foreground inline-flex shrink-0">
                      <FiCheck aria-hidden="true" size={12} />
                    </span>
                    Mark Done
                  </MenuItem>
                  <MenuItem
                    class="data-highlighted:bg-accent flex w-full cursor-pointer items-center gap-2 rounded px-2 py-1.5 text-left text-xs transition-colors outline-none"
                    onSelect={() => void archiveMissionOnServer(current().id)}
                    value="archive"
                  >
                    <span class="text-muted-foreground inline-flex shrink-0">
                      <FiArchive aria-hidden="true" size={12} />
                    </span>
                    Archive
                  </MenuItem>
                </MenuContent>
              </Menu>
              <MarkDoneConfirmDialog
                branch={current().branch}
                busy={busy()}
                onConfirm={() => void markMissionDone(current().id)}
                onOpenChange={setConfirmMarkDoneOpen}
                open={confirmMarkDoneOpen()}
              />
            </div>
          </Show>
        );
      }}
    </Show>
  );
};
