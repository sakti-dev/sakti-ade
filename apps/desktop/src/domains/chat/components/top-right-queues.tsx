import { type Component, createEffect, For, Show } from "solid-js";

import { createLogger } from "~/shared/lib/logger";

import {
  clearInterrupted,
  dismissResumeToast,
  type InterruptedMission,
  interruptedMissions,
  permissionQueue,
  type QueuedPermission,
  removePermission,
  resumeToastDismissed,
} from "../stores/notification-queue-store";

export interface TopRightQueuesProps {
  onPermissionReply: (permission: QueuedPermission, optionId: string) => void;
  onOpenMission: (workspaceId: string) => void;
  onResumeAll: (missions: InterruptedMission[]) => Promise<void> | void;
}

export const TopRightQueues: Component<TopRightQueuesProps> = (props) => {
  const log = createLogger({ domain: "CHAT", module: "TopRightQueues" });

  createEffect(
    () =>
      permissionQueue().map((p) => ({
        id: p.id,
        title: p.title,
        workspaceId: p.workspaceId,
      })),
    (items) => {
      if (items.length > 0) {
        log.info("render_permissions", { count: items.length, items });
      }
    }
  );

  const showResumeToast = () =>
    interruptedMissions().length > 0 && !resumeToastDismissed();

  const handleResumeAll = async (): Promise<void> => {
    const missions = interruptedMissions();
    clearInterrupted();
    await props.onResumeAll(missions);
  };

  return (
    <div
      aria-live="polite"
      class="pointer-events-none fixed top-12 right-4 z-50 flex w-80 flex-col gap-2"
      data-testid="top-right-queues"
    >
      <Show when={showResumeToast()}>
        <div
          class="pointer-events-auto rounded-lg border border-[#27272c] bg-[#18181b] p-3 text-xs text-zinc-200 shadow-lg"
          data-testid="resume-all-toast"
          role="status"
        >
          <div class="mb-2 font-medium">
            {interruptedMissions().length}{" "}
            {interruptedMissions().length === 1
              ? "mission was"
              : "missions were"}{" "}
            interrupted
          </div>
          <div class="flex items-center gap-2">
            <button
              class="rounded bg-zinc-100 px-2.5 py-1 font-medium text-zinc-900 hover:bg-zinc-200"
              onClick={() => void handleResumeAll()}
              type="button"
            >
              Resume All
            </button>
            <button
              class="rounded border border-[#27272c] px-2.5 py-1 text-zinc-300 hover:bg-zinc-800"
              onClick={dismissResumeToast}
              type="button"
            >
              Dismiss
            </button>
          </div>
        </div>
      </Show>

      <For each={permissionQueue()}>
        {(perm) => (
          <div
            class="pointer-events-auto rounded-lg border border-[#27272c] bg-[#18181b] p-3 text-xs text-zinc-200 shadow-lg"
            data-permission-id={perm.id}
            role="region"
          >
            <div class="mb-1 text-[11px] text-zinc-400">{perm.missionName}</div>
            <div class="mb-2.5 font-medium text-zinc-100">{perm.title}</div>
            <div class="flex items-center gap-1.5">
              <button
                class="rounded bg-zinc-100 px-2 py-1 font-medium text-zinc-900 hover:bg-zinc-200"
                onClick={() => {
                  removePermission(perm.id);
                  props.onPermissionReply(perm, perm.approveOptionId);
                }}
                type="button"
              >
                Approve
              </button>
              <Show when={perm.approveAlwaysOptionId}>
                {(alwaysOpt) => (
                  <button
                    class="rounded border border-[#27272c] px-2 py-1 text-zinc-200 hover:bg-zinc-800"
                    onClick={() => {
                      removePermission(perm.id);
                      props.onPermissionReply(perm, alwaysOpt());
                    }}
                    type="button"
                  >
                    Allow session
                  </button>
                )}
              </Show>
              <button
                class="rounded border border-[#27272c] px-2 py-1 text-zinc-300 hover:bg-zinc-800"
                onClick={() => {
                  removePermission(perm.id);
                  props.onPermissionReply(perm, perm.denyOptionId);
                }}
                type="button"
              >
                Deny
              </button>
              <button
                class="ml-auto rounded px-2 py-1 text-zinc-400 hover:bg-zinc-800 hover:text-zinc-200"
                onClick={() => props.onOpenMission(perm.workspaceId)}
                type="button"
              >
                Open Mission
              </button>
            </div>
          </div>
        )}
      </For>
    </div>
  );
};
