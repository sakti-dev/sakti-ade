import { createMemo, Show } from "solid-js";

import { ChatView } from "~/domains/chat/components/chat-view";

import type { Tab } from "../stores/tabs-store";
import {
  activeTabId,
  agentTabTarget,
  CHAT_TAB_ID,
  fileTabFileName,
  fileTabRequest,
  isPlanSpecTab,
  scriptTabScriptName,
  tabs,
} from "../stores/tabs-store";
import { AgentChatView } from "./agent-chat-view";
import { FileViewer } from "./file-viewer";
import { ScriptRunnerView } from "./script-runner-view";
import { SpecViewer } from "./spec-viewer";

interface FileTabInfo {
  fileName: string;
  tab: Tab;
}

const fileTabInfo = (tabId: string, workspaceTabs: readonly Tab[]): FileTabInfo | null => {
  const tab = workspaceTabs.find((candidate) => candidate.id === tabId);
  if (!tab) {
    return null;
  }
  const fileName = fileTabFileName(tab.id);
  return fileName === null ? null : { fileName, tab };
};

const GenericTabPlaceholder = () => (
  <div class="p-6">
    <h1 class="text-foreground text-lg font-semibold tracking-tight">Sakti Code</h1>
    <p class="text-muted-foreground mt-2 text-sm">Content for this tab will appear here.</p>
  </div>
);

const NonFileTabContent = () => {
  const activeAgent = createMemo(() => agentTabTarget(activeTabId()));
  const activeScript = createMemo(() => scriptTabScriptName(activeTabId()));

  return (
    <Show
      fallback={<GenericTabPlaceholder />}
      when={
        activeTabId() === CHAT_TAB_ID ||
        isPlanSpecTab(activeTabId()) ||
        activeAgent() !== undefined ||
        activeScript() !== null
      }
    >
      <Show
        fallback={
          <Show
            fallback={
              <Show fallback={<ChatView />} when={activeScript()}>
                {(scriptName) => <ScriptRunnerView scriptName={scriptName()} />}
              </Show>
            }
            when={activeAgent()}
          >
            {(target) => <AgentChatView target={target()} />}
          </Show>
        }
        when={isPlanSpecTab(activeTabId())}
      >
        <SpecViewer />
      </Show>
    </Show>
  );
};

/**
 * Center tab body. File tabs render the read-only {@link FileViewer}, which
 * owns its own content/diff reads so the tab store stays a pure tab list.
 */
export const TabContent = () => {
  const fileTab = createMemo(() => fileTabInfo(activeTabId(), tabs()));
  // The reveal request (line, file/diff surface) is resolved per open, so a
  // second `Contents` hit in the same file re-targets the open tab.
  const revealRequest = createMemo(() => {
    const info = fileTab();
    return info === null ? undefined : fileTabRequest(info.tab.id);
  });

  return (
    <Show fallback={<NonFileTabContent />} when={fileTab()}>
      {(info) => <FileViewer path={info().fileName} request={() => revealRequest()} />}
    </Show>
  );
};
