import { For, Show } from "solid-js";

import { cn } from "../../../shared/lib/cn";
import { activateTab, activeTabId, closeTab, openTab, tabs } from "../stores/tabs-store";
import type { Tab } from "../stores/tabs-store";

const TabItem = (props: { tab: Tab }) => {
  const isActive = () => activeTabId() === props.tab.id;

  return (
    <div class="relative inline-flex">
      <button
        aria-selected={isActive() ? "true" : "false"}
        class={cn("ws-tab", isActive() && "ws-tab-active")}
        onClick={() => activateTab(props.tab.id)}
        role="tab"
        title={props.tab.pinned ? `${props.tab.title} (pinned)` : props.tab.title}
        type="button"
      >
        <Show when={props.tab.pinned}>
          <span aria-hidden="true" class="text-[10px] text-[#9ca3af]">
            ◆
          </span>
        </Show>
        <span class="ws-tab-title">{props.tab.title}</span>
      </button>
      <Show when={!props.tab.pinned}>
        <button
          aria-label={`Close ${props.tab.title}`}
          class="ws-tab-close"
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
  <div aria-label="Workspace tabs" class="ws-tabs flex-1" role="tablist">
    <For each={tabs()}>{(tab) => <TabItem tab={tab} />}</For>
    <button
      aria-label="New tab"
      class="ws-new-tab"
      onClick={() => openTab()}
      title="New Tab"
      type="button"
    >
      +
    </button>
  </div>
);
