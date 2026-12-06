import { Show } from "solid-js";

import { ChatView } from "~/domains/chat/components/chat-view";

import type { Tab } from "../stores/tabs-store";
import {
  activeTabId,
  CHAT_TAB_ID,
  fileTabFileName,
  scriptTabScriptName,
  tabs,
} from "../stores/tabs-store";
import { ScriptRunnerView } from "./script-runner-view";

interface FileTabInfo {
  fileName: string;
  tab: Tab;
}

const fileTabInfo = (
  tabId: string,
  workspaceTabs: readonly Tab[]
): FileTabInfo | null => {
  const tab = workspaceTabs.find((candidate) => candidate.id === tabId);
  if (!tab) {
    return null;
  }
  const fileName = fileTabFileName(tab.id);
  return fileName === null ? null : { fileName, tab };
};

const GenericTabPlaceholder = () => (
  <div class="p-6">
    <h1 class="text-foreground text-lg font-semibold tracking-tight">
      Sakti Code
    </h1>
    <p class="text-muted-foreground mt-2 text-sm">
      Content for this tab will appear here.
    </p>
  </div>
);

const NonFileTabContent = () => (
  <Show
    fallback={<GenericTabPlaceholder />}
    when={
      activeTabId() === CHAT_TAB_ID ||
      scriptTabScriptName(activeTabId()) !== null
    }
  >
    <Show fallback={<ChatView />} when={scriptTabScriptName(activeTabId())}>
      {(scriptName) => <ScriptRunnerView scriptName={scriptName()} />}
    </Show>
  </Show>
);

export const TabContent = () => (
  <Show
    fallback={<NonFileTabContent />}
    when={fileTabInfo(activeTabId(), tabs())}
  >
    {(fileTab) => (
      <section
        aria-label={`File preview: ${fileTab().fileName}`}
        class="flex h-full flex-col"
      >
        <div class="border-border text-muted-foreground flex h-9 shrink-0 items-center border-b px-3 text-xs font-medium">
          {fileTab().fileName}
        </div>
        <div class="flex flex-1 items-center justify-center">
          <p class="text-muted-foreground text-xs">
            Preview for{" "}
            <span class="text-muted-foreground">{fileTab().fileName}</span> will
            appear here.
          </p>
        </div>
      </section>
    )}
  </Show>
);
