import { computed, signal } from "nsh";
import type { TreeItem } from "nsh/base";
import { changes, type Change } from "./testing/sample-changes";
import {
  projectIds,
  repositories,
  type SampleFile,
  type SampleProjectId,
} from "./testing/sample-repositories";
import { useMissionWorktreeFiles } from "./useMissionWorktreeFiles";
import { useMissionGit } from "./mission-git/useMissionGit";
import type { MissionChange } from "./mission-git/changes";

export function fileName(path: string) {
  return path.slice(path.lastIndexOf("/") + 1);
}

function makeTree(paths: readonly string[], query: string) {
  const items: TreeItem[] = [];
  const folders = new Map<string, TreeItem[]>();
  for (const file of paths) {
    if (query && !file.toLowerCase().includes(query)) continue;
    const parts = file.split("/");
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
    children.push({ id: file, label: fileName(file) });
  }
  return { items, folders: [...folders.keys()] };
}

type RepositoryTab = { id: string; projectName: string; scope: string; mission?: string } & (
  | { kind: "file"; file: SampleFile }
  | { kind: "diff"; change: Change | null; patch: string }
  | { kind: "mission-diff"; changeId: string | null; path?: string }
);

export function useRepositoryFiles(
  missionId: () => string,
  visible: () => boolean,
  gitVisible: () => boolean,
) {
  const worktree = useMissionWorktreeFiles(missionId, visible);
  const missionGit = useMissionGit(missionId, gitVisible);
  const projectId = signal<SampleProjectId>("api");
  const queries = signal<Record<SampleProjectId, string>>({ api: "", desktop: "" });
  const expandedFolders = signal<Record<SampleProjectId, string[]>>({
    api: ["src"],
    desktop: ["src"],
  });
  const worktreeQueries = signal<Record<string, string>>({});
  const worktreeFolders = signal<Record<string, string[]>>({});
  const treeSelection = signal<Record<string, string>>({});
  const allTabs = signal<RepositoryTab[]>([]);
  const selectedTab = signal<string | null>(null);
  const tabs = () => allTabs().filter((tab) => (tab.mission ?? "") === missionId());
  const activeId = () => (tabs().some((tab) => tab.id === selectedTab()) ? selectedTab() : null);
  const lastOpened = signal<{ id: string } | null>(null);

  const query = () => queries()[projectId()];
  const fileScope = () => (missionId() ? worktree.key() : projectId());
  const fileQuery = () => (missionId() ? (worktreeQueries()[fileScope()] ?? "") : query());
  const fileFilter = () => fileQuery().trim().toLowerCase();
  const tree = computed(() =>
    makeTree(
      missionId() ? worktree.paths() : repositories[projectId()].files.map(({ path }) => path),
      fileFilter(),
    ),
  );

  function openTab(tab: RepositoryTab) {
    allTabs.update((entries) =>
      entries.some(({ id }) => id === tab.id)
        ? entries.map((entry) => (entry.id === tab.id ? tab : entry))
        : [...entries, tab],
    );
    selectedTab.set(tab.id);
    lastOpened.set({ id: tab.id });
  }

  function openFile(path: string) {
    if (missionId()) {
      void worktree.read(path).then((result) => {
        if (!result || missionId() !== result.mission) return;
        const scope = result.mission + ":" + result.project.id;
        openTab({
          id: "file:" + scope + ":" + path,
          scope,
          mission: result.mission,
          projectName: result.project.name,
          kind: "file",
          file: result.file,
        });
      });
      return;
    }
    openSampleReference(projectId(), path);
  }

  function openSampleReference(project: SampleProjectId, path: string) {
    const file = repositories[project].files.find((entry) => entry.path === path);
    if (!file) return;
    const mission = missionId();
    openTab({
      id: "sample-file:" + mission + ":" + project + ":" + path,
      scope: project,
      mission,
      projectName: repositories[project].name,
      kind: "file",
      file,
    });
  }

  function diffTabId(change: Change | null) {
    const key = change ? change.stage + ":" + change.path : "all";
    return "diff:" + projectId() + ":" + key;
  }

  function openDiff(change: Change | null) {
    const project = projectId();
    openTab({
      id: diffTabId(change),
      scope: project,
      projectName: repositories[project].name,
      kind: "diff",
      change,
      patch: change?.patch ?? changes[project].map((entry) => entry.patch).join(""),
    });
  }

  function missionDiffTabId(change: MissionChange | null) {
    return "mission-diff:" + missionId() + ":" + (change?.id ?? "all");
  }

  function openMissionDiff(change: MissionChange | null) {
    const mission = missionId();
    if (!mission) return;
    openTab({
      id: missionDiffTabId(change),
      scope: mission,
      mission,
      projectName: change?.project ?? "",
      kind: "mission-diff",
      changeId: change?.id ?? null,
      path: change?.path,
    });
  }

  function selectTab(id: string) {
    const tab = tabs().find((entry) => entry.id === id);
    if (!tab) return;
    selectedTab.set(id);
    if (tab.kind === "file") {
      treeSelection.set({ ...treeSelection(), [tab.scope]: tab.file.path });
    }
  }

  function closeTab(id: string) {
    const index = tabs().findIndex((tab) => tab.id === id);
    if (index < 0) return;
    const remaining = tabs().filter((tab) => tab.id !== id);
    allTabs.update((entries) => entries.filter((tab) => tab.id !== id));
    if (selectedTab() !== id) return;
    const next = remaining[index - 1] ?? remaining[index];
    if (next) selectTab(next.id);
    else selectedTab.set(null);
  }

  return {
    projectId,
    query,
    fileQuery,
    showingSamples: () => !missionId(),
    fileProjects: (): { id: string; name: string }[] =>
      missionId()
        ? worktree.projects()
        : projectIds.map((id) => ({ id, name: repositories[id].name })),
    fileProjectId: () => (missionId() ? worktree.currentProject()?.id : projectId()),
    fileProjectName: () =>
      missionId() ? worktree.currentProject()?.name : repositories[projectId()].name,
    selectFileProject: (id: string) => {
      if (missionId()) worktree.selectProject(id);
      else if (id === "api" || id === "desktop") projectId.set(id);
    },
    fileNotice: () => (missionId() ? worktree.notice() : null),
    fileError: () => (missionId() ? worktree.openError() : null),
    incomplete: () => !!missionId() && worktree.incomplete(),
    modified: (path: string) =>
      !missionId() &&
      repositories[projectId()].files.some(
        (file) => file.path === path && "modified" in file && file.modified,
      ),
    tree,
    tabs,
    activeId,
    lastOpened,
    selectedPath: () => treeSelection()[fileScope()] ?? null,
    expanded: () =>
      fileFilter()
        ? tree().folders
        : missionId()
          ? (worktreeFolders()[fileScope()] ?? [])
          : expandedFolders()[projectId()],
    setQuery: (value: string) => queries.set({ ...queries(), [projectId()]: value }),
    setFileQuery: (value: string) => {
      if (missionId()) worktreeQueries.set({ ...worktreeQueries(), [fileScope()]: value });
      else queries.set({ ...queries(), [projectId()]: value });
    },
    setExpanded: (expanded: string[]) => {
      if (fileFilter()) return;
      if (missionId()) worktreeFolders.set({ ...worktreeFolders(), [fileScope()]: expanded });
      else expandedFolders.set({ ...expandedFolders(), [projectId()]: expanded });
    },
    selectPath: (path: string) => treeSelection.set({ ...treeSelection(), [fileScope()]: path }),
    openFile,
    openSampleReference,
    openDiff,
    diffTabId,
    missionGit,
    openMissionDiff,
    missionDiffTabId,
    selectTab,
    closeTab,
  };
}
