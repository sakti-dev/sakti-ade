import { For, Show } from "solid-js";

import { cn } from "~/shared/lib/cn";

import "./workspace-tabs.css";

import { activateTab, activeTabId, closeTab, openTab, tabs } from "../stores/tabs-store";
import type { Tab } from "../stores/tabs-store";
import { MissionMergeControl } from "./mission-merge-control";
import { RunMenu } from "./run-menu";

const TabItem = (props: { tab: Tab }) => {
  const isActive = () => activeTabId() === props.tab.id;

  return (
    <div
      class="relative inline-flex"
      role="presentation"
      onAuxClick={(event) => {
        if (event.button === 1 && !props.tab.pinned) {
          event.preventDefault();
          closeTab(props.tab.id);
        }
      }}
      onMouseDown={(event) => {
        if (event.button === 1 && !props.tab.pinned) {
          event.preventDefault();
        }
      }}
    >
      <button
        aria-selected={isActive() ? "true" : "false"}
        class={cn("ws-tab", props.tab.pinned && "ws-tab-first", isActive() && "ws-tab-active")}
        onClick={() => activateTab(props.tab.id)}
        role="tab"
        title={props.tab.pinned ? `${props.tab.title} (pinned)` : props.tab.title}
        type="button"
      >
        <Show when={props.tab.pinned}>
          <span aria-hidden="true" class="text-muted-foreground text-[10px]">
            ◆
          </span>
        </Show>
        <span class="truncate">{props.tab.title}</span>
      </button>
      <Show when={!props.tab.pinned}>
        <button
          aria-label={`Close ${props.tab.title}`}
          class="text-muted-foreground hover:bg-accent hover:text-foreground absolute top-1/2 right-1.5 z-10 inline-grid h-4 w-4 -translate-y-1/2 cursor-pointer place-items-center rounded-full text-[13px] leading-none transition-colors"
          onClick={() => closeTab(props.tab.id)}
          title={`Close ${props.tab.title}`}
          type="button"
        >
          ×
        </button>
      </Show>
    </div>
  );
};

export const WorkspaceTabs = () => (
  <div
    aria-label="Workspace tabs"
    class="flex min-w-0 flex-1 items-end gap-2 self-stretch pt-[6px]"
    role="tablist"
  >
    <For each={tabs()}>{(tab) => <TabItem tab={tab} />}</For>
    <button
      aria-label="New tab"
      class="text-muted-foreground hover:bg-accent hover:text-foreground mb-1.5 ml-0.5 inline-flex h-[22px] w-[22px] cursor-pointer items-center justify-center rounded bg-transparent text-sm"
      onClick={() => openTab()}
      title="New Tab"
      type="button"
    >
      +
    </button>
    <div class="ml-auto flex items-center gap-1.5">
      <RunMenu />
      <MissionMergeControl />
    </div>
  </div>
);
