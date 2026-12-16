import { computed, signal } from "nsh";
import type { TreeItem } from "nsh/base";
import { changes, type Change } from "./testing/sample-changes";
import { repositories, type SampleFile, type SampleProjectId } from "./testing/sample-repositories";

export function fileName(path: string) {
  return path.slice(path.lastIndexOf("/") + 1);
}

function makeTree(files: readonly SampleFile[], query: string) {
  const items: TreeItem[] = [];
  const folders = new Map<string, TreeItem[]>();
  for (const file of files) {
    if (query && !file.path.toLowerCase().includes(query)) continue;
    const parts = file.path.split("/");
    let children = items;
    let path = "";
    for (const part of parts.slice(0, -1)) {
      path = path ? path + "/" + part : part;
      let entries = folders.get(path);
      if (!entries) {
        entries = [];
        folders.set(path, entries);
        children.push({ id: path, label: part, children: entries });
      }
      children = entries;
    }
    children.push({ id: file.path, label: fileName(file.path) });
  }
  return { items, folders: [...folders.keys()] };
}

type RepositoryTab = { id: string; projectId: SampleProjectId } & (
  | { kind: "file"; file: SampleFile }
  | { kind: "diff"; change: Change | null; patch: string }
);

export function useRepositoryFiles() {
  const projectId = signal<SampleProjectId>("api");
  const queries = signal<Record<SampleProjectId, string>>({ api: "", desktop: "" });
  const expandedFolders = signal<Record<SampleProjectId, string[]>>({
    api: ["src"],
    desktop: ["src"],
  });
  const treeSelection = signal<Partial<Record<SampleProjectId, string>>>({});
  const tabs = signal<RepositoryTab[]>([]);
  const activeId = signal<string | null>(null);

  const query = () => queries()[projectId()];
  const normalizedQuery = () => query().trim().toLowerCase();
  const tree = computed(() => makeTree(repositories[projectId()].files, normalizedQuery()));

  function openTab(tab: RepositoryTab) {
    if (!tabs().some((entry) => entry.id === tab.id)) tabs.set([...tabs(), tab]);
    activeId.set(tab.id);
  }

  function openFile(path: string) {
    const project = projectId();
    const file = repositories[project].files.find((entry) => entry.path === path);
    if (!file) return;
    openTab({ id: "file:" + project + ":" + path, projectId: project, kind: "file", file });
  }

  function diffTabId(change: Change | null) {
    const key = change ? change.stage + ":" + change.path : "all";
    return "diff:" + projectId() + ":" + key;
  }

  function openDiff(change: Change | null) {
    const project = projectId();
    openTab({
      id: diffTabId(change),
      projectId: project,
      kind: "diff",
      change,
      patch: change?.patch ?? changes[project].map((entry) => entry.patch).join(""),
    });
  }

  function selectTab(id: string) {
    const tab = tabs().find((entry) => entry.id === id);
    if (!tab) return;
    activeId.set(id);
    if (tab.kind === "file") {
      treeSelection.set({ ...treeSelection(), [tab.projectId]: tab.file.path });
    }
  }

  function closeTab(id: string) {
    const index = tabs().findIndex((tab) => tab.id === id);
    if (index < 0) return;
    const remaining = tabs().filter((tab) => tab.id !== id);
    tabs.set(remaining);
    if (activeId() !== id) return;
    const next = remaining[index - 1] ?? remaining[index];
    if (next) selectTab(next.id);
    else activeId.set(null);
  }

  return {
    projectId,
    query,
    tree,
    tabs,
    activeId,
    selectedPath: () => treeSelection()[projectId()] ?? null,
    expanded: () => (normalizedQuery() ? tree().folders : expandedFolders()[projectId()]),
    setQuery: (value: string) => queries.set({ ...queries(), [projectId()]: value }),
    setExpanded: (expanded: string[]) => {
      if (!normalizedQuery())
        expandedFolders.set({ ...expandedFolders(), [projectId()]: expanded });
    },
    selectPath: (path: string) => treeSelection.set({ ...treeSelection(), [projectId()]: path }),
    openFile,
    openDiff,
    diffTabId,
    selectTab,
    closeTab,
  };
}
