import { computed, effect, signal, untracked } from "nsh";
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
import type { checkoutChanges } from "./mission-git/changes";
import type { Project } from "~/domains/project/projects-api";
import { useProjectRepository } from "./useProjectRepository";

export type RepositoryChange = Change | ReturnType<typeof checkoutChanges>["entries"][number];

export function useSelectOpenedRepositoryTab(
  files: ReturnType<typeof useRepositoryFiles> | undefined,
  select: (id: string) => void,
) {
  if (!files) return;
  let handled = untracked(files.lastOpened);
  effect(() => {
    const opened = files.lastOpened();
    if (opened && opened !== handled)
      untracked(() => {
        if (files.tabs().some(({ id }) => id === opened.id)) select(opened.id);
      });
    handled = opened;
  });
}

export function fileName(path: string) {
  return path.slice(path.lastIndexOf("/") + 1);
}

function compareFileTreeItems(left: TreeItem, right: TreeItem) {
  if (!!left.children !== !!right.children) return left.children ? -1 : 1;
  return left.label.localeCompare(right.label);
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
  items.sort(compareFileTreeItems);
  for (const children of folders.values()) children.sort(compareFileTreeItems);
  return { items, folders: [...folders.keys()] };
}

type RepositoryTab = { id: string; projectName: string; scope: string; mission?: string } & (
  | { kind: "file"; file: SampleFile }
  | { kind: "diff"; change: RepositoryChange | null; patch: string; notice?: string }
  | { kind: "mission-diff"; changeId: string | null; path?: string }
);

export function useRepositoryFiles(
  missionId: () => string,
  visible: () => boolean,
  gitVisible: () => boolean,
  project: () => Project | undefined,
  preview: boolean,
) {
  const worktree = useMissionWorktreeFiles(missionId, visible);
  const missionGit = useMissionGit(missionId, gitVisible);
  const local = useProjectRepository(
    () => (!missionId() && !preview ? project() : undefined),
    visible,
    gitVisible,
  );
  const showingSamples = () => preview && !missionId();
  const browsingProject = () => !missionId() && !preview && !!project();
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
  const tabs = () =>
    allTabs().filter((tab) =>
      missionId()
        ? tab.mission === missionId()
        : !tab.mission && (preview || tab.scope === project()?.project_id),
    );
  const activeId = () =>
    tabs().some((tab) => tab.id === selectedTab()) ? selectedTab() : (tabs()[0]?.id ?? null);
  const lastOpened = signal<{ id: string } | null>(null);

  const query = () => queries()[projectId()];
  const fileScope = () =>
    missionId() ? worktree.key() : showingSamples() ? projectId() : (project()?.project_id ?? "");
  const fileQuery = () => (showingSamples() ? query() : (worktreeQueries()[fileScope()] ?? ""));
  const fileFilter = () => fileQuery().trim().toLowerCase();
  const tree = computed(() =>
    makeTree(
      missionId()
        ? worktree.paths()
        : showingSamples()
          ? repositories[projectId()].files.map(({ path }) => path)
          : local.paths(),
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
    if (showingSamples()) {
      openSampleReference(projectId(), path);
    } else if (browsingProject()) {
      void local.read(path).then((result) => {
        if (!result || !browsingProject() || project()?.project_id !== result.project.project_id)
          return;
        const scope = result.project.project_id;
        openTab({
          id: "file:" + scope + ":" + path,
          scope,
          projectName: result.project.name,
          kind: "file",
          file: result.file,
        });
      });
    }
  }

  function openSampleReference(project: SampleProjectId, path: string) {
    if (!preview) return;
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

  function diffTabId(change: RepositoryChange | null) {
    const key = !change ? "all" : "key" in change ? change.key : change.stage + ":" + change.path;
    return "diff:" + fileScope() + ":" + key;
  }

  const checkoutChanges = () =>
    showingSamples() ? changes[projectId()] : (local.changes()?.entries ?? []);
  function openDiff(change: RepositoryChange | null) {
    if (!showingSamples() && !browsingProject()) return;
    const patch =
      change?.patch ??
      checkoutChanges()
        .map((entry) => entry.patch)
        .join("");
    openTab({
      id: diffTabId(change),
      scope: fileScope(),
      projectName: showingSamples() ? repositories[projectId()].name : (project()?.name ?? ""),
      kind: "diff",
      change,
      patch,
      notice:
        change && "notice" in change
          ? change.notice
          : !patch
            ? "No text diffs available."
            : undefined,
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
    const wasActive = activeId() === id;
    const remaining = tabs().filter((tab) => tab.id !== id);
    allTabs.update((entries) => entries.filter((tab) => tab.id !== id));
    if (!wasActive) return;
    const next = remaining[index - 1] ?? remaining[index];
    if (next) selectTab(next.id);
    else selectedTab.set(null);
  }

  return {
    projectId,
    query,
    fileQuery,
    showingSamples,
    browsingProject,
    hasScope: () => !!missionId() || showingSamples() || browsingProject(),
    checkoutChanges,
    gitNotice: local.gitNotice,
    gitIncomplete: () => !preview && !!local.changes()?.incomplete,
    checkoutKey: fileScope,
    fileProjects: (): { id: string; name: string }[] =>
      missionId()
        ? worktree.projects()
        : showingSamples()
          ? projectIds.map((id) => ({ id, name: repositories[id].name }))
          : [],
    fileProjectId: () => (missionId() ? worktree.currentProject()?.id : fileScope()),
    fileProjectName: () =>
      missionId()
        ? worktree.currentProject()?.name
        : showingSamples()
          ? repositories[projectId()].name
          : project()?.name,
    selectFileProject: (id: string) => {
      if (missionId()) worktree.selectProject(id);
      else if (id === "api" || id === "desktop") projectId.set(id);
    },
    fileNotice: () =>
      missionId() ? worktree.notice() : showingSamples() ? null : local.fileNotice(),
    fileError: () =>
      missionId() ? worktree.openError() : showingSamples() ? null : local.openError(),
    incomplete: () => (missionId() ? worktree.incomplete() : !preview && local.incomplete()),
    modified: (path: string) =>
      showingSamples()
        ? repositories[projectId()].files.some(
            (file) => file.path === path && "modified" in file && file.modified,
          )
        : browsingProject() && checkoutChanges().some((change) => change.path === path),
    tree,
    tabs,
    activeId,
    lastOpened,
    selectedPath: () => treeSelection()[fileScope()] ?? null,
    expanded: () =>
      fileFilter()
        ? tree().folders
        : showingSamples()
          ? expandedFolders()[projectId()]
          : (worktreeFolders()[fileScope()] ?? []),
    setQuery: (value: string) => queries.set({ ...queries(), [projectId()]: value }),
    setFileQuery: (value: string) => {
      if (!showingSamples()) worktreeQueries.set({ ...worktreeQueries(), [fileScope()]: value });
      else queries.set({ ...queries(), [projectId()]: value });
    },
    setExpanded: (expanded: string[]) => {
      if (fileFilter()) return;
      if (!showingSamples()) worktreeFolders.set({ ...worktreeFolders(), [fileScope()]: expanded });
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
