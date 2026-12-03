import { For, Show } from "solid-js";

import { cn } from "../../../shared/lib/cn";
import {
  activeWorkspaceId,
  archiveMission,
  missions,
  PLAN_WORKSPACE_ID,
  setActiveWorkspaceId,
} from "../stores/workspace-store";
import type { Mission, MissionStatus } from "../stores/workspace-store";

const STATUS_DOT_CLASSES: Record<MissionStatus, string> = {
  running: "bg-[#22c55e]",
  review: "bg-[#f59e0b]",
  error: "bg-[#ef4444]",
};

const MissionItem = (props: { mission: Mission }) => {
  const isActive = () => activeWorkspaceId() === props.mission.id;

  return (
    <div class="group flex items-start gap-1">
      <button
        aria-pressed={isActive() ? "true" : "false"}
        class={cn(
          "flex min-w-0 flex-1 flex-col gap-1 rounded-md border px-2.5 py-2 text-left transition-colors",
          isActive()
            ? "border-[#34343b] bg-[#222226]"
            : "border-transparent hover:border-[#27272c] hover:bg-[#2a2a2f]"
        )}
        onClick={() => setActiveWorkspaceId(props.mission.id)}
        title={props.mission.goal}
        type="button"
      >
        <span class="flex items-center gap-2">
          <span
            aria-hidden="true"
            class={cn(
              "h-1.5 w-1.5 shrink-0 rounded-full",
              STATUS_DOT_CLASSES[props.mission.status]
            )}
          />
          <span class="truncate text-xs font-medium text-[#ececef]">
            {props.mission.name}
          </span>
        </span>
        <span class="line-clamp-2 text-[11px] leading-snug text-[#a1a1aa]">
          {props.mission.goal}
        </span>
        <span class="font-mono text-[10.5px] text-[#9ca3af]">
          {props.mission.branch}
        </span>
      </button>
      <button
        aria-label={`Archive ${props.mission.name}`}
        class="mt-1 flex h-6 w-6 shrink-0 items-center justify-center rounded-md text-[#9ca3af] opacity-0 transition-opacity group-hover:opacity-100 hover:bg-[#2a2a2f] hover:text-[#ececef] focus-visible:opacity-100"
        onClick={() => archiveMission(props.mission.id)}
        title={`Archive ${props.mission.name}`}
        type="button"
      >
        ✕
      </button>
    </div>
  );
};

export const WorkspaceSidebar = () => (
  <nav aria-label="Workspaces" class="flex flex-col">
    <button
      aria-pressed={
        activeWorkspaceId() === PLAN_WORKSPACE_ID ? "true" : "false"
      }
      class={cn(
        "flex items-center justify-between rounded-md border px-2.5 py-1.5 text-xs font-medium transition-colors",
        activeWorkspaceId() === PLAN_WORKSPACE_ID
          ? "border-[#34343b] bg-[#222226] text-[#ececef]"
          : "border-transparent text-[#a1a1aa] hover:bg-[#2a2a2f] hover:text-[#ececef]"
      )}
      onClick={() => setActiveWorkspaceId(PLAN_WORKSPACE_ID)}
      type="button"
    >
      <span>◆ Plan</span>
      <span class="font-mono text-[10.5px] text-[#9ca3af]">main</span>
    </button>

    <div class="flex items-center justify-between px-1 pt-4 pb-1 text-[11px] font-medium tracking-wider text-[#9ca3af] uppercase">
      <span>Missions</span>
    </div>

    <div class="flex flex-col gap-1">
      <For each={missions()}>
        {(mission) => <MissionItem mission={mission} />}
      </For>
    </div>

    <Show when={missions().length === 0}>
      <p class="px-2 text-[11px] text-[#9ca3af]">No active missions</p>
    </Show>
  </nav>
);
