import {
  FiAlertCircle,
  FiCheckCircle,
  FiChevronRight,
  FiCircle,
  FiClock,
  FiCompass,
  FiDisc,
  FiPauseCircle,
} from "solid-icons/fi";
import { createSignal, For, Match, Show, Switch } from "solid-js";

import {
  lastUserMessageForWorkspace,
  workspaceStatus,
} from "~/domains/chat/stores/chat-store";
import { cn } from "~/shared/lib/cn";
import { createMachine } from "~/shared/lib/state-machine";
import { computePopoverPosition, PopoverContent } from "~/shared/ui/popover";
import type { PopoverPosition } from "~/shared/ui/popover";
import { WorkingIndicator } from "~/shared/ui/working-indicator";

import {
  createDelayedClose,
  MISSION_POPOVER_ESTIMATED_HEIGHT,
  MissionPopoverBody,
} from "./mission-popover-body";

import {
  activeWorkspaceId,
  MISSION_STATUS_LABELS,
  MISSION_STATUSES,
  missions,
  planWorkspaceId,
  setActiveWorkspaceId,
} from "../stores/workspace-store";
import type {
  AgentStatus,
  Mission,
  MissionStatus,
} from "../stores/workspace-store";

const resolveLiveAgentStatus = (
  workspaceId: string,
  fallback?: AgentStatus
): AgentStatus | undefined => {
  const runStatus = workspaceStatus()[workspaceId];
  if (runStatus === "streaming" || runStatus === "needs_approval") {
    return "running";
  }
  if (runStatus === "interrupted") {
    return "stopped";
  }
  return fallback;
};

const AGENT_ICON_CLASSES: Record<AgentStatus, string> = {
  idle: "text-success",
  running: "text-success",
  stopped: "text-muted-foreground",
  error: "text-destructive",
};

const AgentStatusIcon = (props: { status?: AgentStatus }) => {
  const status = () => props.status ?? "idle";
  const iconClass = () =>
    cn("inline-flex shrink-0", AGENT_ICON_CLASSES[status()]);

  return (
    <Switch
      fallback={
        <span aria-hidden="true" class={iconClass()}>
          <FiCheckCircle size={12} />
        </span>
      }
    >
      <Match when={status() === "running"}>
        <WorkingIndicator />
      </Match>
      <Match when={status() === "stopped"}>
        <span aria-hidden="true" class={iconClass()}>
          <FiPauseCircle size={12} />
        </span>
      </Match>
      <Match when={status() === "error"}>
        <span aria-hidden="true" class={iconClass()}>
          <FiAlertCircle size={12} />
        </span>
      </Match>
    </Switch>
  );
};

const STATUS_ICON_CLASSES: Record<MissionStatus, string> = {
  todo: "text-muted-foreground",
  in_progress: "text-warning",
  in_review: "text-primary",
  done: "text-success",
};

const StatusIcon = (props: { status: MissionStatus; class?: string }) => {
  const iconClass = () =>
    cn("inline-flex shrink-0", STATUS_ICON_CLASSES[props.status], props.class);
  if (props.status === "todo") {
    return (
      <span aria-hidden="true" class={iconClass()}>
        <FiCircle size={13} />
      </span>
    );
  }
  if (props.status === "in_progress") {
    return (
      <span aria-hidden="true" class={iconClass()}>
        <FiClock size={13} />
      </span>
    );
  }
  if (props.status === "in_review") {
    return (
      <span aria-hidden="true" class={iconClass()}>
        <FiDisc size={13} />
      </span>
    );
  }
  return (
    <span aria-hidden="true" class={iconClass()}>
      <FiCheckCircle size={13} />
    </span>
  );
};

const MissionItem = (props: {
  mission: Mission;
  onHover: (mission: Mission | null, pos?: PopoverPosition) => void;
}) => {
  const isActive = () => activeWorkspaceId() === props.mission.id;
  const lastMessage = () => lastUserMessageForWorkspace(props.mission.id);

  const handleEnter = (event: MouseEvent | FocusEvent) => {
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    props.onHover(
      props.mission,
      computePopoverPosition(rect, MISSION_POPOVER_ESTIMATED_HEIGHT)
    );
  };

  return (
    <button
      aria-pressed={isActive() ? "true" : "false"}
      class={cn(
        "flex w-full items-center gap-2.5 rounded-lg border px-2.5 py-1.5 text-left transition-colors",
        isActive()
          ? "border-input bg-secondary/80"
          : "hover:bg-accent/60 border-transparent"
      )}
      onBlur={() => props.onHover(null)}
      onClick={() => setActiveWorkspaceId(props.mission.id)}
      onFocus={handleEnter}
      onMouseEnter={handleEnter}
      onMouseLeave={() => props.onHover(null)}
      type="button"
    >
      <AgentStatusIcon
        status={resolveLiveAgentStatus(
          props.mission.id,
          props.mission.agentStatus
        )}
      />
      <span class="flex min-w-0 flex-1 flex-col gap-0.5">
        <span class="text-foreground truncate text-xs font-medium">
          {props.mission.name}
        </span>
        <span class="text-muted-foreground truncate font-mono text-[10.5px]">
          {props.mission.workflow === "onboarding" ? "onboarding" : props.mission.branch}
        </span>
        <Show when={lastMessage()}>
          {(message) => (
            <span class="text-muted-foreground/80 truncate text-[11px]">
              {message()}
            </span>
          )}
        </Show>
      </span>
    </button>
  );
};

const MissionCategoryGroup = (props: {
  status: MissionStatus;
  items: Mission[];
  onHover: (mission: Mission | null, pos?: PopoverPosition) => void;
}) => {
  const [expanded, setExpanded] = createSignal(true);

  return (
    <div class="flex flex-col gap-1 pt-3">
      <button
        aria-expanded={expanded() ? "true" : "false"}
        class="group text-foreground/90 hover:text-foreground flex items-center justify-between rounded px-1.5 py-1 text-left text-xs font-semibold transition-colors"
        onClick={() => setExpanded((prev) => !prev)}
        type="button"
      >
        <span class="flex items-center gap-2">
          <StatusIcon status={props.status} />
          <span>{MISSION_STATUS_LABELS[props.status]}</span>
        </span>
        <span
          aria-hidden="true"
          class={cn(
            "text-muted-foreground inline-flex opacity-0 transition-all group-hover:opacity-100",
            expanded() && "rotate-90"
          )}
        >
          <FiChevronRight size={13} />
        </span>
      </button>
      <Show when={expanded()}>
        <div class="flex flex-col gap-1">
          <For each={props.items}>
            {(mission) => (
              <MissionItem mission={mission} onHover={props.onHover} />
            )}
          </For>
        </div>
      </Show>
    </div>
  );
};

const missionsForStatus = (status: MissionStatus) =>
  missions().filter((mission) => mission.status === status);

export const WorkspaceSidebar = () => {
  const popover = createMachine<
    "closed" | "open",
    { mission: Mission | null; pos: PopoverPosition },
    { type: "OPEN"; mission: Mission; pos: PopoverPosition } | { type: "CLOSE" }
  >({
    initial: "closed",
    initialValue: { mission: null, pos: {} },
    states: {
      closed: {
        on: {
          OPEN: (event) => ({
            state: "open",
            value: { mission: event.mission, pos: event.pos },
          }),
        },
      },
      open: {
        on: {
          OPEN: (event) => ({
            state: "open",
            value: { mission: event.mission, pos: event.pos },
          }),
          CLOSE: () => "closed",
        },
      },
    },
  });

  const closeHover = createDelayedClose(() => popover.send({ type: "CLOSE" }));

  const handleHover = (mission: Mission | null, pos: PopoverPosition = {}) => {
    if (mission) {
      closeHover.cancel();
      popover.send({ type: "OPEN", mission, pos });
    } else {
      closeHover.schedule();
    }
  };

  return (
    <nav aria-label="Workspaces" class="flex flex-col">
      <button
        aria-pressed={
          activeWorkspaceId() === planWorkspaceId() ? "true" : "false"
        }
        class={cn(
          "mb-1.5 flex flex-col gap-1.5 rounded-md border px-2.5 py-2 text-left transition-colors",
          activeWorkspaceId() === planWorkspaceId()
            ? "border-primary/40 bg-primary/10 text-foreground"
            : "border-border/80 bg-secondary/40 text-foreground/90 hover:border-muted-foreground/40 hover:bg-secondary/70"
        )}
        onClick={() => setActiveWorkspaceId(planWorkspaceId())}
        type="button"
      >
        <div class="flex w-full items-center gap-1.5 text-xs font-semibold">
          <span class="text-primary flex shrink-0 items-center">
            <FiCompass aria-hidden="true" size={14} />
          </span>
          <span>Plan</span>
          <Show
            when={
              resolveLiveAgentStatus(planWorkspaceId()) === "running"
            }
          >
            <span class="ml-auto flex items-center">
              <WorkingIndicator />
            </span>
          </Show>
        </div>
        <span class="text-muted-foreground text-[11px]">
          Main chat · Create missions
        </span>
      </button>

      <div class="border-border/60 mt-1 border-t pt-2.5">
        <div class="text-muted-foreground px-2 pb-1 text-[10.5px] font-medium tracking-wider uppercase">
          Missions
        </div>
      </div>

      <For each={MISSION_STATUSES}>
        {(status) => (
          <Show when={missionsForStatus(status).length > 0}>
            <MissionCategoryGroup
              items={missionsForStatus(status)}
              onHover={handleHover}
              status={status}
            />
          </Show>
        )}
      </For>

      <Show when={missions().length === 0}>
        <p class="text-muted-foreground px-2 pt-3 text-[11px]">
          No active missions
        </p>
      </Show>

      <PopoverContent
        class="fixed left-[238px] flex w-[320px] flex-col gap-2"
        onMouseEnter={closeHover.cancel}
        onMouseLeave={closeHover.schedule}
        open={popover.state() === "open" && Boolean(popover.value().mission)}
        role="tooltip"
        side="right"
        style={popover.value().pos}
      >
        <Show when={popover.value().mission}>
          {(mission) => <MissionPopoverBody mission={mission()} showChanges />}
        </Show>
      </PopoverContent>
    </nav>
  );
};
