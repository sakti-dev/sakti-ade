import type {
  FileSearchGroupDto,
  FileSearchResultDto,
  WorkspaceContextDto,
  WorkspaceFileTreeDto,
} from "@sakti-code/server";
import { createSignal, createStore, flush, reconcile } from "solid-js";

import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import {
  fetchWorkspaceContext,
  fetchWorkspaceFileSearch,
  fetchWorkspaceFileTree,
} from "~/shared/lib/server-api";
import type { WsClient } from "~/shared/lib/ws-client";

export const INSPECTOR_PANES = ["files", "context"] as const;

export type InspectorPane = (typeof INSPECTOR_PANES)[number];

export const INSPECTOR_PANE_LABELS: Record<InspectorPane, string> = {
  context: "Context",
  files: "Files",
};

/** `Names` browses the file tree; `Contents` searches inside files. */
export const FILE_MODES = ["names", "contents"] as const;

export type FileMode = (typeof FILE_MODES)[number];

export const FILE_MODE_LABELS: Record<FileMode, string> = {
  contents: "Contents",
  names: "Names",
};

export const FILE_SEARCH_PLACEHOLDER = "Find in files";
export const FILE_NAME_PLACEHOLDER = "Find files";

const [activePane, setActivePane] = createSignal<InspectorPane>("files");
const [filesMode, setFilesMode] = createSignal<FileMode>("names");
const [filesQuery, setFilesQuery] = createSignal("");
const [changesOnly, setChangesOnly] = createSignal(false);
const [fileTree, setFileTree] = createSignal<WorkspaceFileTreeDto | null>(null);
const [fileTreeLoading, setFileTreeLoading] = createSignal(false);
const [fileTreeError, setFileTreeError] = createSignal<string | null>(null);
const [searchGroups, setSearchGroups] = createSignal<
  readonly FileSearchGroupDto[]
>([]);
const [searchTruncated, setSearchTruncated] = createSignal(false);
const [searching, setSearching] = createSignal(false);
/** Bumped by turn end / file-mutating tools / focus to force a re-read. */
const [filesRefreshTick, setFilesRefreshTick] = createSignal(0);
/** Per-workspace expanded folder state (folders start collapsed by default). */
const [expandedFolders, setExpandedFolders] = createStore<
  Record<string, Record<string, boolean>>
>({});

const isFolderExpanded = (workspaceId: string, folderPath: string): boolean =>
  expandedFolders[workspaceId]?.[folderPath] === true;

const toggleFolderExpanded = (
  workspaceId: string,
  folderPath: string
): void => {
  setExpandedFolders((draft) => {
    const map = draft[workspaceId];
    if (!map) {
      draft[workspaceId] = { [folderPath]: true };
      return;
    }
    map[folderPath] = map[folderPath] !== true;
  });
};

/** Live `GET /workspaces/:id/context` payload for the Context pane. */
const [workspaceContext, setWorkspaceContext] =
  createSignal<WorkspaceContextDto | null>(null);
const [contextLoading, setContextLoading] = createSignal(false);
const [contextError, setContextError] = createSignal<string | null>(null);

let unsubscribe: (() => void) | null = null;
let unsubscribeContext: (() => void) | null = null;

/**
 * Tool calls that can rewrite the working tree: their completion invalidates
 * the tree and its git badges without an OS file watcher.
 */
const FILE_MUTATING_TOOL_PATTERN =
  /(?:^|[_\-. ])(?:apply_?patch|bash|create|delete|edit|exec|execute|move|multi_?replace|patch|remove|replace|shell|write)(?:$|[_\-. ]|\d)/iu;

const isFileMutatingTool = (name: string): boolean =>
  FILE_MUTATING_TOOL_PATTERN.test(name);

const isActiveWorkspace = (workspaceId: string): boolean =>
  workspaceId === activeContextKey();

/** Per-pane read counters, so only the newest request for a pane commits. */
const readSeqs = new Map<string, number>();

const beginRead = (resource: string): number => {
  const seq = (readSeqs.get(resource) ?? 0) + 1;
  readSeqs.set(resource, seq);
  return seq;
};

/**
 * Drops a read that a newer one of the same pane superseded, or that resolved
 * after the user switched workspaces. Shared by the Files and Context panes.
 */
const isStaleRead = (
  resource: string,
  seq: number,
  workspaceId: string
): boolean => readSeqs.get(resource) !== seq || !isActiveWorkspace(workspaceId);

interface WorkspaceReadPlan<T> {
  /** Pane key: only the newest request for this pane commits. */
  readonly resource: string;
  readonly workspaceId: string;
  readonly read: () => Promise<T | null>;
  /** Applies the resolved value (also `null`) to the pane's signals. */
  readonly commit: (value: T | null) => void;
  /** Resets the pane when there is no active workspace at all. */
  readonly clear: () => void;
  readonly setLoading: (loading: boolean) => void;
}

/**
 * Runs one workspace-scoped read: `resource` keeps only the newest request of
 * a pane, `clear` handles a workspace-less inspector, and the resolved value
 * reaches `commit` unless the read went stale.
 */
const readWorkspace = <T>(plan: WorkspaceReadPlan<T>): Promise<void> => {
  const seq = beginRead(plan.resource);
  if (plan.workspaceId.length === 0) {
    flush(() => {
      plan.clear();
      plan.setLoading(false);
    });
    return Promise.resolve();
  }
  plan.setLoading(true);
  return plan.read().then((value) => {
    if (isStaleRead(plan.resource, seq, plan.workspaceId)) {
      return;
    }
    flush(() => {
      plan.commit(value);
      plan.setLoading(false);
    });
  });
};

/** Writes one file tree (or its absence) into the Files pane signals. */
const applyFileTree = (tree: WorkspaceFileTreeDto | null): void => {
  setFileTree(tree);
  setFileTreeError(tree === null ? "Files are unavailable." : null);
};

/** Re-reads the tree for a workspace; stale responses are dropped. */
const refreshFileTree = (
  workspaceId: string = activeContextKey()
): Promise<void> =>
  readWorkspace<WorkspaceFileTreeDto>({
    clear: () => applyFileTree(null),
    commit: applyFileTree,
    read: () => fetchWorkspaceFileTree(workspaceId),
    resource: "tree",
    setLoading: setFileTreeLoading,
    workspaceId,
  });

/** Writes one search result (or its absence) into the Contents signals. */
const applyFileSearch = (result: FileSearchResultDto | null): void => {
  setSearchGroups(result?.groups ?? []);
  setSearchTruncated(result?.truncated ?? false);
};

/** Runs a `Contents` search; only the newest query wins. */
const runFileSearch = (workspaceId: string, query: string): Promise<void> => {
  const trimmed = query.trim();
  if (trimmed.length === 0) {
    // Cancels any in-flight search so a late response cannot repopulate the
    // list after the user cleared the input.
    beginRead("search");
    flush(() => {
      applyFileSearch(null);
      setSearching(false);
    });
    return Promise.resolve();
  }
  return readWorkspace<FileSearchResultDto>({
    clear: () => applyFileSearch(null),
    commit: applyFileSearch,
    read: () => fetchWorkspaceFileSearch(workspaceId, trimmed),
    resource: "search",
    setLoading: setSearching,
    workspaceId,
  });
};

/**
 * Invalidates the tree after an agent turn, a file-mutating tool call, or a
 * focus event. Ignored for workspaces the inspector is not showing: switching
 * workspaces re-reads the tree anyway.
 */
const requestFilesRefresh = (
  workspaceId: string = activeContextKey()
): void => {
  if (!isActiveWorkspace(workspaceId)) {
    return;
  }
  flush(() => {
    setFilesRefreshTick((tick) => tick + 1);
  });
};

/**
 * Routes `turn.end` and settled file-mutating `acp.update` tool calls into
 * refresh ticks — no recursive OS file watcher involved.
 */
const connectFilesRefresh = (client: WsClient): void => {
  unsubscribe?.();
  unsubscribe = client.onEvent((event) => {
    if (event.type === "turn.end") {
      requestFilesRefresh(event.workspaceId);
      return;
    }
    if (event.type !== "acp.update" || event.payload.kind !== "tool_call") {
      return;
    }
    if (event.payload.status === "pending") {
      return;
    }
    const toolName = event.payload.toolName ?? event.payload.toolKind;
    if (isFileMutatingTool(toolName)) {
      requestFilesRefresh(event.workspaceId);
    }
  });
};

const disconnectFilesRefresh = (): void => {
  unsubscribe?.();
  unsubscribe = null;
};

/** Writes one Context payload (or its absence) into the pane signals. */
const applyWorkspaceContext = (context: WorkspaceContextDto | null): void => {
  setWorkspaceContext(context);
  setContextError(context === null ? "Context is unavailable." : null);
};

/**
 * Reads the Context pane payload for one workspace; stale responses (the user
 * switched workspaces mid-flight) are dropped exactly like the Files tree.
 */
const refreshWorkspaceContext = (
  workspaceId: string = activeContextKey()
): Promise<void> =>
  readWorkspace<WorkspaceContextDto>({
    clear: () => applyWorkspaceContext(null),
    commit: applyWorkspaceContext,
    read: () => fetchWorkspaceContext(workspaceId),
    resource: "context",
    setLoading: setContextLoading,
    workspaceId,
  });

/**
 * Re-reads Context on `turn.end` (history/`/compact` grow then) and on every
 * coalesced `workspace.usage` frame, so the token card and estimated shares
 * track streaming and compaction without a polling timer.
 */
const connectContextRefresh = (client: WsClient): void => {
  unsubscribeContext?.();
  unsubscribeContext = client.onEvent((event) => {
    if (event.type === "turn.end" || event.type === "workspace.usage") {
      if (!isActiveWorkspace(event.workspaceId)) {
        return;
      }
      void refreshWorkspaceContext(event.workspaceId);
    }
  });
};

const disconnectContextRefresh = (): void => {
  unsubscribeContext?.();
  unsubscribeContext = null;
};

/** Test seam: resets every Files pane signal to its boot state. */
const resetFilesState = (): void => {
  flush(() => {
    setFilesMode("names");
    setFilesQuery("");
    setChangesOnly(false);
    setFileTree(null);
    setFileTreeError(null);
    setFileTreeLoading(false);
    setSearchGroups([]);
    setSearchTruncated(false);
    setSearching(false);
    setExpandedFolders(reconcile({}));
  });
  beginRead("tree");
  beginRead("search");
};

/** Test seam: resets the Context pane signals to their boot state. */
const resetContextState = (): void => {
  beginRead("context");
  flush(() => {
    setWorkspaceContext(null);
    setContextError(null);
    setContextLoading(false);
  });
};

export {
  activePane,
  changesOnly,
  connectContextRefresh,
  connectFilesRefresh,
  contextError,
  contextLoading,
  disconnectContextRefresh,
  disconnectFilesRefresh,
  fileTree,
  fileTreeError,
  fileTreeLoading,
  filesMode,
  filesQuery,
  filesRefreshTick,
  isFolderExpanded,
  refreshFileTree,
  refreshWorkspaceContext,
  requestFilesRefresh,
  resetContextState,
  resetFilesState,
  runFileSearch,
  searchGroups,
  searchTruncated,
  searching,
  setActivePane,
  setChangesOnly,
  setFilesMode,
  setFilesQuery,
  toggleFolderExpanded,
  workspaceContext,
};
