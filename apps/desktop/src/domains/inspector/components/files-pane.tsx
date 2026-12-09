import type { FileGitFlag, FileTreeFileDto } from "@sakti-code/server";
import {
  createEffect,
  createMemo,
  For,
  onCleanup,
  Show,
} from "solid-js";

import { openFileTab } from "~/domains/tabs/stores/tabs-store";
import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import { cn } from "~/shared/lib/cn";
import { Segmented } from "~/shared/ui/segmented";
import { Tree, TreeItem } from "~/shared/ui/tree";

import {
  changesOnly,
  FILE_MODE_LABELS,
  FILE_MODES,
  FILE_NAME_PLACEHOLDER,
  FILE_SEARCH_PLACEHOLDER,
  fileTree,
  fileTreeError,
  fileTreeLoading,
  filesMode,
  filesQuery,
  filesRefreshTick,
  isFolderExpanded,
  refreshFileTree,
  requestFilesRefresh,
  runFileSearch,
  searchGroups,
  searchTruncated,
  searching,
  setChangesOnly,
  setFilesMode,
  setFilesQuery,
  toggleFolderExpanded,
} from "../stores/inspector-store";

const STATUS_TONE: Record<FileGitFlag, string> = {
  A: "text-success",
  D: "text-destructive",
  M: "text-warning",
  R: "text-info",
  U: "text-success",
};

interface FolderTreeNode {
  readonly changedCount: number;
  readonly children: TreeNode[];
  readonly depth: number;
  readonly kind: "folder";
  readonly name: string;
  readonly path: string;
}

interface FileTreeNode {
  readonly depth: number;
  readonly kind: "file";
  readonly name: string;
  readonly path: string;
  readonly status: FileGitFlag | null;
}

type TreeNode = FileTreeNode | FolderTreeNode;

const matchesQuery = (filePath: string, query: string): boolean =>
  query.length === 0 || filePath.toLowerCase().includes(query);

const compareNodes = (a: TreeNode, b: TreeNode): number => {
  if (a.kind !== b.kind) {
    return a.kind === "folder" ? -1 : 1;
  }
  return a.name.localeCompare(b.name, undefined, { sensitivity: "base" });
};

const sortTree = (nodes: TreeNode[]): void => {
  nodes.sort(compareNodes);
  for (const node of nodes) {
    if (node.kind === "folder") {
      sortTree(node.children);
    }
  }
};

/**
 * Builds a VS Code-style hierarchical tree (folders first, sorted
 * alphabetically) once per file-list / filter change.
 */
const buildTree = (
  files: readonly FileTreeFileDto[],
  changedCounts: ReadonlyMap<string, number>
): readonly TreeNode[] => {
  const root: TreeNode[] = [];
  const foldersByPath = new Map<string, FolderTreeNode>();

  for (const file of files) {
    const segments = file.path.split("/");
    const directories = segments.slice(0, -1);
    let parentChildren = root;
    let prefix = "";

    for (const [index, directory] of directories.entries()) {
      prefix = prefix === "" ? directory : `${prefix}/${directory}`;
      let folder = foldersByPath.get(prefix);
      if (!folder) {
        folder = {
          changedCount: changedCounts.get(prefix) ?? 0,
          children: [],
          depth: index,
          kind: "folder",
          name: directory,
          path: prefix,
        };
        foldersByPath.set(prefix, folder);
        parentChildren.push(folder);
      }
      parentChildren = folder.children;
    }

    parentChildren.push({
      depth: directories.length,
      kind: "file",
      name: segments.at(-1) ?? file.path,
      path: file.path,
      status: file.status,
    });
  }

  sortTree(root);
  return root;
};

const FILE_MODE_OPTIONS = FILE_MODES.map((mode) => ({
  label: FILE_MODE_LABELS[mode],
  value: mode,
}));

const ModeSwitch = () => (
  <Segmented
    label="File browse mode"
    onChange={setFilesMode}
    options={FILE_MODE_OPTIONS}
    value={filesMode()}
  />
);

const TreeNodeRow = (props: {
  readonly node: TreeNode;
  readonly forceExpand: () => boolean;
}) => {
  const workspaceId = () => activeContextKey();

  if (props.node.kind === "file") {
    const file = props.node;
    return (
      <TreeItem
        depth={file.depth}
        kind="file"
        label={file.name}
        meta={
          <Show when={file.status}>
            {(status) => (
              <span
                class={cn("text-[10px] font-semibold", STATUS_TONE[status()])}
              >
                {status()}
              </span>
            )}
          </Show>
        }
        onSelect={() => openFileTab(file.path)}
      />
    );
  }

  const folder = props.node;
  const expanded = () =>
    props.forceExpand() || isFolderExpanded(workspaceId(), folder.path);

  return (
    <>
      <TreeItem
        depth={folder.depth}
        expanded={expanded()}
        kind="folder"
        label={folder.name}
        meta={
          <Show when={folder.changedCount > 0}>
            <span class="text-warning text-[10px] font-semibold">
              {folder.changedCount}
            </span>
          </Show>
        }
        onSelect={() => {
          if (!props.forceExpand()) {
            toggleFolderExpanded(workspaceId(), folder.path);
          }
        }}
      />
      <Show when={expanded()}>
        <For each={folder.children}>
          {(child) => (
            <TreeNodeRow forceExpand={props.forceExpand} node={child} />
          )}
        </For>
      </Show>
    </>
  );
};

const NamesList = () => {
  const changedCounts = createMemo(() => {
    const counts = new Map<string, number>();
    for (const folder of fileTree()?.folders ?? []) {
      counts.set(folder.path, folder.changedCount);
    }
    return counts;
  });

  const filteredFiles = createMemo(() => {
    const query = filesQuery().trim().toLowerCase();
    const onlyChanged = changesOnly();
    return (fileTree()?.files ?? []).filter(
      (file) =>
        matchesQuery(file.path, query) && (!onlyChanged || file.status !== null)
    );
  });

  const treeNodes = createMemo(() =>
    buildTree(filteredFiles(), changedCounts())
  );

  const forceExpand = createMemo(
    () => filesQuery().trim().length > 0 || changesOnly()
  );

  return (
    <>
      <Tree aria-label="Workspace files">
        <For each={treeNodes()}>
          {(node) => <TreeNodeRow forceExpand={forceExpand} node={node} />}
        </For>
      </Tree>
      <Show when={treeNodes().length === 0}>
        <p class="text-muted-foreground px-2 text-xs">
          {changesOnly() ? "No changed files." : "No files match."}
        </p>
      </Show>
    </>
  );
};

const ContentsList = () => (
  <>
    <For each={searchGroups()}>
      {(group) => (
        <div class="mb-2">
          <button
            class="text-foreground hover:bg-secondary flex w-full cursor-pointer items-center truncate rounded-sm px-2 py-1 text-left text-[11px] font-medium transition-colors"
            onClick={() => openFileTab(group.path)}
            type="button"
          >
            <span class="truncate">{group.path}</span>
          </button>
          <For each={group.matches}>
            {(match) => (
              <button
                class="hover:bg-secondary flex w-full cursor-pointer items-baseline gap-2 rounded-sm px-2 py-0.5 text-left transition-colors"
                onClick={() =>
                  openFileTab(group.path, {
                    line: match.line,
                  })
                }
                type="button"
              >
                <span class="text-muted-foreground shrink-0 text-[10px] tabular-nums">
                  {match.line}:{match.column}
                </span>
                <span class="text-muted-foreground truncate font-mono text-[11px]">
                  {match.preview}
                </span>
              </button>
            )}
          </For>
        </div>
      )}
    </For>
    <Show when={searching()}>
      <p class="text-muted-foreground px-2 text-xs">Searching…</p>
    </Show>
    <Show
      when={
        !searching() &&
        filesQuery().trim().length > 0 &&
        searchGroups().length === 0
      }
    >
      <p class="text-muted-foreground px-2 text-xs">No matches.</p>
    </Show>
    <Show when={!searching() && filesQuery().trim().length === 0}>
      <p class="text-muted-foreground px-2 text-xs">
        Search file contents across the workspace.
      </p>
    </Show>
    <Show when={searchTruncated()}>
      <p class="text-muted-foreground px-2 text-[10px]">
        Showing the first matches only.
      </p>
    </Show>
  </>
);

/**
 * Live **Files** inspector: `Names` browses the workspace tree with git status
 * flags, `Contents` searches file text through the server. Both refresh on
 * workspace switch, turn end, file-mutating tools, and window focus.
 */
export const FilesPane = () => {
  // Workspace switch, turn end, file-mutating tools, and window focus all
  // converge on the refresh tick so the tree re-reads exactly once per cause.
  createEffect(
    () => [activeContextKey(), filesRefreshTick()] as const,
    ([workspaceId]) => {
      void refreshFileTree(workspaceId);
    }
  );

  // `Contents` search follows the query, the mode, and the same refresh tick.
  createEffect(
    () => ({
      mode: filesMode(),
      query: filesQuery(),
      tick: filesRefreshTick(),
      workspaceId: activeContextKey(),
    }),
    (state) => {
      if (state.mode !== "contents" || state.query.trim().length === 0) {
        return;
      }
      void runFileSearch(state.workspaceId, state.query);
    }
  );

  // Window focus re-reads the tree: returning to the app after an external
  // edit should not require a turn. A listener is enough — no OS watcher.
  const onWindowFocus = () => requestFilesRefresh();
  window.addEventListener("focus", onWindowFocus);
  onCleanup(() => window.removeEventListener("focus", onWindowFocus));

  const changeCount = () =>
    (fileTree()?.files ?? []).filter((file) => file.status !== null).length;

  return (
    <div class="flex flex-col gap-2">
      <ModeSwitch />

      <div class="flex items-center gap-1.5">
        <input
          aria-label={
            filesMode() === "names"
              ? FILE_NAME_PLACEHOLDER
              : FILE_SEARCH_PLACEHOLDER
          }
          class="border-border bg-background text-foreground placeholder:text-muted-foreground focus:border-ring min-w-0 flex-1 rounded-md border px-2 py-1 text-xs focus:outline-none"
          onInput={(event) => setFilesQuery(event.currentTarget.value)}
          placeholder={
            filesMode() === "names"
              ? FILE_NAME_PLACEHOLDER
              : FILE_SEARCH_PLACEHOLDER
          }
          type="text"
          value={filesQuery()}
        />
        <button
          aria-pressed={changesOnly() ? "true" : "false"}
          class={cn(
            "shrink-0 cursor-pointer rounded-md border px-2 py-1 text-[11px] font-medium transition-colors",
            changesOnly()
              ? "border-warning/40 bg-warning/10 text-warning"
              : "border-border text-muted-foreground hover:text-foreground"
          )}
          onClick={() => setChangesOnly(!changesOnly())}
          title="Show only changed files"
          type="button"
        >
          Changes
          <Show when={changeCount() > 0}>
            <span class="ml-1 tabular-nums">{changeCount()}</span>
          </Show>
        </button>
      </div>

      <Show when={fileTreeError()}>
        {(message) => <p class="text-destructive px-2 text-xs">{message()}</p>}
      </Show>

      <Show when={filesMode() === "names"} fallback={<ContentsList />}>
        <Show
          fallback={
            <Show when={fileTreeLoading()}>
              <p class="text-muted-foreground px-2 text-xs">Loading files…</p>
            </Show>
          }
          when={fileTree() !== null}
        >
          <NamesList />
        </Show>
      </Show>
    </div>
  );
};
