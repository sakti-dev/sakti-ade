import { Show } from "solid-js";

import { ChatView } from "../../chat/components/chat-view";
import type { Tab } from "../stores/tabs-store";
import { CHAT_TAB_ID, activeTabId, fileTabFileName, tabs } from "../stores/tabs-store";

interface FileTabInfo {
  tab: Tab;
  fileName: string;
}

const fileTabInfo = (tabId: string, workspaceTabs: Tab[]): FileTabInfo | null => {
  const tab = workspaceTabs.find((candidate) => candidate.id === tabId);
  if (!tab) {
    return null;
  }
  const fileName = fileTabFileName(tab.id);
  return fileName === null ? null : { tab, fileName };
};

const GenericTabPlaceholder = () => (
  <div class="p-6">
    <h1 class="text-lg font-semibold tracking-tight text-[#ececef]">Sakti Code</h1>
    <p class="mt-2 text-sm text-[#a1a1aa]">Content for this tab will appear here.</p>
  </div>
);

const NonFileTabContent = () => (
  <Show fallback={<GenericTabPlaceholder />} when={activeTabId() === CHAT_TAB_ID}>
    <ChatView />
  </Show>
);

export const TabContent = () => (
  <Show fallback={<NonFileTabContent />} when={fileTabInfo(activeTabId(), tabs())}>
    {(fileTab) => (
      <section aria-label={`File preview: ${fileTab().fileName}`} class="flex h-full flex-col">
        <div class="flex h-9 shrink-0 items-center border-b border-[#27272c] px-3 text-xs font-medium text-[#a1a1aa]">
          {fileTab().fileName}
        </div>
        <div class="flex flex-1 items-center justify-center">
          <p class="text-xs text-[#6b7280]">
            Preview for <span class="text-[#a1a1aa]">{fileTab().fileName}</span> will appear here.
          </p>
        </div>
      </section>
    )}
  </Show>
);
