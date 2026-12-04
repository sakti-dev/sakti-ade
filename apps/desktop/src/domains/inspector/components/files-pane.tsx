import { createMemo, createSignal, For, Show } from "solid-js";

import { openFileTab } from "~/domains/tabs/stores/tabs-store";
import { Tree, TreeItem } from "~/shared/ui/tree";

import { FILE_TREE } from "../stores/inspector-store";

const isFolderName = (name: string): boolean =>
  !name.includes(".") || name.startsWith(".");

export const FilesPane = () => {
  const [query, setQuery] = createSignal("");
  const [collapsed, setCollapsed] = createSignal<Record<string, boolean>>({});

  const toggleFolder = (key: string) => {
    setCollapsed((prev) => ({ ...prev, [key]: !prev[key] }));
  };

  const visibleFiles = createMemo(() => {
    const q = query().trim().toLowerCase();
    if (q) {
      return FILE_TREE.filter((entry) => entry.name.toLowerCase().includes(q));
    }

    const result: (typeof FILE_TREE)[number][] = [];
    let hiddenBelowDepth: number | null = null;
    const state = collapsed();

    for (const entry of FILE_TREE) {
      if (hiddenBelowDepth !== null) {
        if (entry.depth > hiddenBelowDepth) {
          continue;
        }
        hiddenBelowDepth = null;
      }
      result.push(entry);
      if (isFolderName(entry.name) && state[`${entry.depth}:${entry.name}`]) {
        hiddenBelowDepth = entry.depth;
      }
    }
    return result;
  });

  return (
    <div class="flex flex-col gap-2">
      <input
        aria-label="Find files"
        class="border-border bg-background text-foreground placeholder:text-muted-foreground focus:border-ring w-full rounded-md border px-2 py-1 text-xs focus:outline-none"
        onInput={(event) => setQuery(event.currentTarget.value)}
        placeholder="Find files"
        type="text"
        value={query()}
      />
      <Tree aria-label="Workspace files">
        <For each={visibleFiles()}>
          {(entry) => {
            const folder = isFolderName(entry.name);
            const key = `${entry.depth}:${entry.name}`;
            return (
              <TreeItem
                depth={entry.depth}
                expanded={!collapsed()[key]}
                kind={folder ? "folder" : "file"}
                label={entry.name}
                onSelect={() => {
                  if (folder) {
                    toggleFolder(key);
                  } else {
                    openFileTab(entry.name);
                  }
                }}
              />
            );
          }}
        </For>
      </Tree>
      <Show when={visibleFiles().length === 0}>
        <p class="text-muted-foreground px-2 text-xs">No files match.</p>
      </Show>
    </div>
  );
};
