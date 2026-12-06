import type {
  FileSearchGroupDto,
  WorkspaceFileTreeDto,
} from "@sakti-code/server";
import { createSignal, flush } from "solid-js";

import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import {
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

let searchSeq = 0;
let unsubscribe: (() => void) | null = null;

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

/** Re-reads the tree for a workspace; stale responses are dropped. */
const refreshFileTree = async (
  workspaceId: string = activeContextKey()
): Promise<void> => {
  if (workspaceId.length === 0) {
    flush(() => {
      setFileTree(null);
      setFileTreeError(null);
    });
    return;
  }
  setFileTreeLoading(true);
  const tree = await fetchWorkspaceFileTree(workspaceId);
  if (!isActiveWorkspace(workspaceId)) {
    return;
  }
  flush(() => {
    setFileTree(tree);
    setFileTreeError(tree === null ? "Files are unavailable." : null);
    setFileTreeLoading(false);
  });
};

/** Runs a `Contents` search; only the newest query wins. */
const runFileSearch = async (
  workspaceId: string,
  query: string
): Promise<void> => {
  searchSeq += 1;
  const seq = searchSeq;
  const trimmed = query.trim();
  if (trimmed.length === 0) {
    flush(() => {
      setSearchGroups([]);
      setSearchTruncated(false);
      setSearching(false);
    });
    return;
  }
  setSearching(true);
  const result = await fetchWorkspaceFileSearch(workspaceId, trimmed);
  if (seq !== searchSeq || !isActiveWorkspace(workspaceId)) {
    return;
  }
  flush(() => {
    setSearchGroups(result?.groups ?? []);
    setSearchTruncated(result?.truncated ?? false);
    setSearching(false);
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
  });
  searchSeq += 1;
};

export {
  activePane,
  changesOnly,
  connectFilesRefresh,
  disconnectFilesRefresh,
  fileTree,
  fileTreeError,
  fileTreeLoading,
  filesMode,
  filesQuery,
  filesRefreshTick,
  refreshFileTree,
  requestFilesRefresh,
  resetFilesState,
  runFileSearch,
  searchGroups,
  searchTruncated,
  searching,
  setActivePane,
  setChangesOnly,
  setFilesMode,
  setFilesQuery,
};
