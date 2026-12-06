import { createMemo, createSignal, flush } from "solid-js";

import { activeContextKey } from "~/domains/workspace/stores/workspace-store";

export const CHAT_TAB_ID = "chat";

export interface Tab {
  id: string;
  title: string;
  pinned: boolean;
}

export interface WorkspaceTabsState {
  tabs: Tab[];
  activeTabId: string;
}

/** Which surface a File tab shows; the **File / Diff** toggle drives it. */
export type FileTabView = "file" | "diff";

/**
 * One request to reveal an opened File tab: the line a `Contents` search hit
 * pointed at, and the surface to show. `nonce` changes on every open so an
 * already-focused tab re-reveals instead of silently ignoring the click.
 */
export interface FileTabRequest {
  readonly view: FileTabView;
  readonly nonce: number;
  readonly line?: number;
}

export interface OpenFileTabOptions {
  /** 1-based line to scroll to and highlight (Contents search hits). */
  readonly line?: number;
  /** Open directly on the unified diff instead of the file content. */
  readonly diffMode?: boolean;
}

const CHAT_TAB: Tab = { id: CHAT_TAB_ID, title: "Chat", pinned: true };

const createDefaultState = (): WorkspaceTabsState => ({
  tabs: [CHAT_TAB],
  activeTabId: CHAT_TAB_ID,
});

const defaultState = () => createDefaultState();

const [tabsByScope, setTabsByScope] = createSignal<
  Record<string, WorkspaceTabsState>
>({});
const [nextTabNumber, setNextTabNumber] = createSignal(1);
const [fileTabRequests, setFileTabRequests] = createSignal<
  Record<string, FileTabRequest>
>({});
let nextRevealNonce = 1;

const scopeKey = createMemo(() => activeContextKey());

const scopeState = (key: string): WorkspaceTabsState =>
  tabsByScope()[key] ?? defaultState();

const updateScope = (
  update: (state: WorkspaceTabsState) => WorkspaceTabsState
): void => {
  const key = scopeKey();
  setTabsByScope((prev) => {
    const current = prev[key] ?? defaultState();
    return { ...prev, [key]: update(current) };
  });
};

const tabs = createMemo(() => scopeState(scopeKey()).tabs);

const activeTabId = createMemo(() => scopeState(scopeKey()).activeTabId);

const FILE_TAB_PREFIX = "file:";
const SCRIPT_TAB_PREFIX = "script:";

const fileTabId = (fileName: string): string => `${FILE_TAB_PREFIX}${fileName}`;

const fileTabFileName = (tabId: string): string | null => {
  if (!tabId.startsWith(FILE_TAB_PREFIX)) {
    return null;
  }
  return tabId.slice(FILE_TAB_PREFIX.length);
};

const scriptTabId = (scriptName: string): string =>
  `${SCRIPT_TAB_PREFIX}${scriptName}`;

const scriptTabScriptName = (tabId: string): string | null => {
  if (!tabId.startsWith(SCRIPT_TAB_PREFIX)) {
    return null;
  }
  return tabId.slice(SCRIPT_TAB_PREFIX.length);
};

/** Opens (or activates) the dedicated runner tab for a named script. */
const openScriptTab = (scriptName: string): void => {
  flush(() => {
    const id = scriptTabId(scriptName);
    updateScope((state) => {
      const existing = state.tabs.find((tab) => tab.id === id);
      if (existing) {
        return { ...state, activeTabId: id };
      }
      return {
        tabs: [...state.tabs, { id, pinned: false, title: scriptName }],
        activeTabId: id,
      };
    });
  });
};

const openTab = (title?: string): void => {
  flush(() => {
    const number = nextTabNumber();
    const tab: Tab = {
      id: `tab-${number}`,
      title: title ?? `Tab ${number}`,
      pinned: false,
    };
    setNextTabNumber(number + 1);
    updateScope((state) => ({
      tabs: [...state.tabs, tab],
      activeTabId: tab.id,
    }));
  });
};

/**
 * Opens (or focuses) the read-only File tab for a workspace-relative path and
 * records the reveal request the viewer consumes (line, file/diff surface).
 */
const openFileTab = (
  relativePath: string,
  options: OpenFileTabOptions = {}
): void => {
  flush(() => {
    const id = fileTabId(relativePath);
    const request: FileTabRequest = {
      nonce: nextRevealNonce,
      view: options.diffMode === true ? "diff" : "file",
      ...(options.line === undefined ? {} : { line: options.line }),
    };
    nextRevealNonce += 1;
    setFileTabRequests((prev) => ({ ...prev, [id]: request }));
    updateScope((state) => {
      if (state.tabs.some((tab) => tab.id === id)) {
        return { ...state, activeTabId: id };
      }
      return {
        tabs: [...state.tabs, { id, title: relativePath, pinned: false }],
        activeTabId: id,
      };
    });
  });
};

/** Latest reveal request for a File tab; `undefined` before its first open. */
const fileTabRequest = (tabId: string): FileTabRequest | undefined =>
  fileTabRequests()[tabId];

const activateTab = (tabId: string): void => {
  flush(() =>
    updateScope((state) => {
      if (!state.tabs.some((tab) => tab.id === tabId)) {
        return state;
      }
      return { ...state, activeTabId: tabId };
    })
  );
};

const closeTab = (tabId: string): void => {
  flush(() =>
    updateScope((state) => {
      const index = state.tabs.findIndex((tab) => tab.id === tabId);
      const closingTab = state.tabs[index];
      // The pinned Chat tab is non-closable.
      if (!closingTab || closingTab.pinned) {
        return state;
      }
      const remaining = state.tabs.filter((tab) => tab.id !== tabId);
      setFileTabRequests((prev) => {
        if (!(tabId in prev)) {
          return prev;
        }
        const next = { ...prev };
        delete next[tabId];
        return next;
      });
      const fallback = remaining[index - 1] ?? remaining.at(-1);
      return {
        tabs: remaining,
        activeTabId:
          state.activeTabId === tabId ? fallback.id : state.activeTabId,
      };
    })
  );
};

const resetTabs = (): void => {
  flush(() => {
    setTabsByScope({});
    setFileTabRequests({});
    setNextTabNumber(1);
  });
};

const hydrateTabsState = (
  storedTabs: Record<string, WorkspaceTabsState>,
  storedNextTabNumber?: number
): void => {
  flush(() => {
    setTabsByScope(storedTabs);
    if (
      typeof storedNextTabNumber === "number" &&
      Number.isFinite(storedNextTabNumber) &&
      storedNextTabNumber >= 1
    ) {
      setNextTabNumber(storedNextTabNumber);
    }
  });
};

export {
  activateTab,
  activeTabId,
  closeTab,
  fileTabFileName,
  fileTabRequest,
  hydrateTabsState,
  nextTabNumber,
  openFileTab,
  openScriptTab,
  openTab,
  resetTabs,
  scriptTabScriptName,
  tabs,
  tabsByScope,
};
