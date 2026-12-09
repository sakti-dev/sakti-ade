import { type Component, createEffect, For, Show } from "solid-js";

import { openScriptTerminal } from "~/domains/terminal/stores/terminal-store";
import { createLogger } from "~/shared/lib/logger";

import {
  clearInterrupted,
  dismissResumeToast,
  dismissScriptToast,
  type InterruptedMission,
  interruptedMissions,
  permissionQueue,
  type QueuedPermission,
  removePermission,
  resumeToastDismissed,
  scriptToasts,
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
          class="border-border bg-popover text-foreground pointer-events-auto rounded-lg border p-3 text-xs shadow-lg"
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
              class="border-border text-foreground hover:bg-accent rounded border px-2.5 py-1"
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
            class="border-border bg-popover text-foreground pointer-events-auto rounded-lg border p-3 text-xs shadow-lg"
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
                    class="border-border text-foreground hover:bg-accent rounded border px-2 py-1"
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
                class="border-border text-muted-foreground hover:bg-accent hover:text-foreground rounded border px-2 py-1"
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

      <For each={scriptToasts()}>
        {(toast) => {
          const passed = () => toast.exitCode === 0;
          const durationText = () =>
            toast.durationMs !== undefined
              ? `${(toast.durationMs / 1000).toFixed(1)}s`
              : null;

          return (
            <div
              class={`bg-popover text-foreground pointer-events-auto rounded-lg border p-2.5 text-xs shadow-lg ${
                passed()
                  ? "border-emerald-500/35"
                  : "border-red-500/40"
              }`}
              data-testid={`script-toast-${toast.scriptName}`}
              role="status"
            >
              <div class="flex items-center gap-2">
                <span
                  aria-hidden="true"
                  class={`inline-block h-1.5 w-1.5 shrink-0 rounded-full ${
                    passed() ? "bg-emerald-400" : "bg-red-400"
                  }`}
                />
                <span class="font-mono font-medium">{toast.scriptName}</span>
                <span
                  class={passed() ? "text-emerald-400" : "text-red-400"}
                >
                  {passed() ? "passed" : `failed (Exit ${toast.exitCode})`}
                </span>
                <Show when={durationText()}>
                  {(d) => (
                    <span class="text-[11px] text-zinc-400 tabular-nums">
                      · {d()}
                    </span>
                  )}
                </Show>
                <button
                  aria-label={`Dismiss ${toast.scriptName} notification`}
                  class="ml-auto rounded px-1 text-zinc-400 hover:bg-zinc-800 hover:text-zinc-200"
                  onClick={() => dismissScriptToast(toast.id)}
                  type="button"
                >
                  ×
                </button>
              </div>
              <Show when={!passed()}>
                <div class="mt-2 flex items-center gap-2">
                  <button
                    class="rounded bg-red-500/20 px-2 py-1 text-[11px] font-medium text-red-300 hover:bg-red-500/30"
                    onClick={() => {
                      dismissScriptToast(toast.id);
                      props.onOpenMission(toast.workspaceId);
                      void openScriptTerminal(
                        toast.workspaceId,
                        toast.scriptName
                      );
                    }}
                    type="button"
                  >
                    View Output
                  </button>
                </div>
              </Show>
            </div>
          );
        }}
      </For>
    </div>
  );
};
