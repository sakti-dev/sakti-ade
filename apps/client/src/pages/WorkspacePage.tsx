import { signal, View, type JSX, type ViewRef } from "nsh";
import { ResizablePanel, ResizablePanelGroup, type TreeRef } from "nsh/base";
import { CaptainScreen } from "../domains/captain/CaptainScreen";
import { useCaptainConversation } from "../domains/captain/hooks/useCaptainConversation";
import { useModelPicker } from "~/domains/agents/useModelPicker";
import { MissionScreen } from "../domains/mission/MissionScreen";
import {
  useWorkspaceNavigation,
  type WorkspaceSection,
} from "../domains/workspace/useWorkspaceNavigation";
import { WorkspaceRail } from "../domains/workspace/WorkspaceRail";
import { WorkspaceHeader } from "../domains/workspace/WorkspaceHeader";
import { SidebarToggle } from "../domains/workspace/SidebarToggle";
import {
  inboxInset,
  railColumnWidth,
  workspacePaneRadius,
  workspaceSidebarWidth,
} from "../domains/workspace/workspace-layout";
import { useWorkspaceRecovery } from "../domains/workspace/useWorkspaceRecovery";
import { WorkspaceRecoveryNotice } from "../domains/workspace/WorkspaceRecoveryNotice";
import { WorkspaceStatusBar } from "../domains/workspace/WorkspaceStatusBar";
import { SettingsPage } from "./SettingsPage";
import { MissionInbox } from "../domains/mission/inbox/MissionInbox";
import { ProjectTabs } from "../domains/project/ProjectTabs";
import { AddProjectView } from "~/domains/project/AddProjectView";
import { ProjectOnboardingCard } from "~/domains/project/ProjectOnboardingCard";
import { ProjectsPopover } from "~/domains/project/ProjectsPopover";
import { useAddProject } from "~/domains/project/hooks/useAddProject";
import { useRecentProjects } from "~/domains/project/hooks/useRecentProjects";
import type { Project } from "~/domains/project/projects-api";
import { useCaptainProjects } from "../domains/project/hooks/useCaptainProjects";
import { usePlanPermission } from "../domains/captain/usePlanPermission";
import { FilesSidebar } from "../domains/repository/FilesSidebar";
import { FileWorkspace } from "../domains/repository/FileWorkspace";
import { GitSidebar } from "../domains/repository/GitSidebar";
import { useRepositoryFiles } from "../domains/repository/useRepositoryFiles";

import { TerminalPanel, TerminalToggle } from "~/domains/terminal/TerminalPanel";
import { useTerminalFont } from "~/domains/terminal/useTerminalFont";
import { ScriptSplitPreview } from "~/domains/scripts/ScriptSplitPreview";
import { ScriptsSidebar } from "~/domains/scripts/ScriptsSidebar";
import { useMissionScripts } from "~/domains/scripts/useMissionScripts";
import {
  terminalMaximum,
  terminalMinimum,
  useTerminalPanel,
} from "~/domains/terminal/useTerminalPanel";

export function WorkspacePage(props: { previewMission?: string }) {
  const navigation = useWorkspaceNavigation(props.previewMission);
  const scriptPreview = signal(false);
  const terminal = useTerminalPanel(navigation.settingsOpen, closeScriptPreview);
  const terminalFont = useTerminalFont();
  const projects = useCaptainProjects();
  const captainPicker = useModelPicker();
  const captainPermission = usePlanPermission();
  const captain = useCaptainConversation(
    {
      selectedIds: projects.selectedIds,
      isAvailable: projects.isAvailable,
      refresh: projects.refreshProjects,
    },
    captainPicker.selection,
  );
  const recent = useRecentProjects();
  const activeProject = signal<string | null>(null);
  const boardRevision = signal(0);
  const dismissedOnboarding = signal<ReadonlySet<string>>(new Set());
  const selectedProject = () =>
    projects.projects().find((project) => project.project_id === activeProject()) ??
    projects.projects()[0];
  const preview = props.previewMission !== undefined;
  const recovery = useWorkspaceRecovery(captain.link, preview);
  const addingProject = signal(false);
  const sidebarOpen = signal(true);
  const missionHeader = signal<{ render: () => JSX.Element } | null>(null);
  function mountMissionHeader(render: () => JSX.Element) {
    const slot = { render };
    missionHeader.set(slot);
    return () => {
      missionHeader.update((current) => (current === slot ? null : current));
    };
  }
  let addProjectButton: ViewRef | undefined;
  let firstProjectAction: ViewRef | undefined;
  function openProject(project: Project, replacing?: string) {
    activeProject.set(project.project_id);
    recent.opened(project, replacing);
    if (addingProject()) {
      navigation.openCaptain();
      closeAddProject();
    }
  }
  const form = useAddProject(projects, openProject);
  function closeAddProject() {
    addingProject.set(false);
    queueMicrotask(() => addProjectButton?.focus());
  }
  function openAddProject() {
    addingProject.set(true);
    queueMicrotask(() => firstProjectAction?.focus());
  }
  const filesOpen = () => navigation.section() === "files";
  const gitOpen = () => navigation.section() === "git";
  const files = useRepositoryFiles(
    navigation.missionId,
    () => filesOpen() && sidebarOpen() && !navigation.settingsOpen() && !addingProject(),
    () => gitOpen() && sidebarOpen() && !navigation.settingsOpen() && !addingProject(),
    selectedProject,
    preview,
  );
  const inboxOpen = () => navigation.section() === "inbox";
  const scriptsOpen = () => navigation.section() === "scripts";
  const onboardingCandidate = () => {
    if (
      preview ||
      addingProject() ||
      navigation.missionId() ||
      navigation.settingsOpen() ||
      !(inboxOpen() || scriptsOpen())
    ) {
      return [];
    }
    const project = selectedProject();
    return project && !dismissedOnboarding().has(project.project_id) ? [project] : [];
  };
  const scripts = useMissionScripts(
    navigation.missionId,
    () => !navigation.settingsOpen() && ((scriptsOpen() && sidebarOpen()) || terminal.visible()),
    () => terminal.visible.set(true),
    () => selectedProject()?.project_id ?? null,
    () => (preview ? null : (selectedProject()?.project_id ?? null)),
  );
  const paneLeft = () => railColumnWidth + (sidebarOpen() ? workspaceSidebarWidth() : 0);
  const visibleMissionHeaders = () => {
    const slot = missionHeader();
    return slot && !addingProject() ? [slot] : [];
  };
  const bottomOpen = () => terminal.visible() || scriptPreview();
  const repositoryOpen = () => filesOpen() || gitOpen();
  let inboxSearch: ViewRef | undefined;
  let filesSearch: ViewRef | undefined;
  let gitSearch: ViewRef | undefined;
  let scriptsTree: TreeRef | undefined;
  let settingsButton: ViewRef | undefined;
  const focusRepositorySearch = () => (gitOpen() ? gitSearch : filesSearch)?.focus();

  function closeScriptPreview() {
    if (!scriptPreview()) return false;
    scriptPreview.set(false);
    if (scriptsOpen()) queueMicrotask(() => scriptsTree?.focus());
    return true;
  }

  function openSection(section: WorkspaceSection) {
    navigation.section.set(section);
    sidebarOpen.set(true);
    queueMicrotask(() => {
      if (section === "inbox") inboxSearch?.focus();
      else if (section === "scripts") scriptsTree?.focus();
      else focusRepositorySearch();
    });
  }
  return (
    <View class="relative min-h-0 flex-1 bg-background">
      <View class={navigation.settingsOpen() ? "hidden" : "min-h-0 flex-1 bg-sidebar"}>
        <WorkspaceHeader
          hideBrand={!sidebarOpen() && !addingProject()}
          leadingWidth={addingProject() ? undefined : paneLeft() + workspacePaneRadius}
          leadingAction={
            <>
              <If when={!addingProject()}>
                <View
                  class={sidebarOpen() ? "flex-1 flex-row justify-end" : "shrink-0 items-center"}
                  style={
                    sidebarOpen()
                      ? { marginRight: workspacePaneRadius + inboxInset }
                      : { width: railColumnWidth }
                  }
                >
                  <SidebarToggle
                    expanded={sidebarOpen()}
                    onPress={() => sidebarOpen.update((open) => !open)}
                  />
                </View>
              </If>
              <If when={visibleMissionHeaders().length > 0}>
                <View
                  accessible={false}
                  class="pointer-events-none absolute inset-y-0 justify-center"
                  style={{ left: paneLeft() }}
                >
                  <View testID="mission-header-divider" class="h-4 w-px bg-workspace-outline" />
                </View>
              </If>
            </>
          }
        >
          <Each of={visibleMissionHeaders()} key={(slot) => slot}>
            {(slot) => slot().render()}
          </Each>
          <View class="min-w-0 shrink flex-row items-center gap-2">
            <ProjectTabs
              projects={projects.projects()}
              activeId={activeProject() ?? projects.projects()[0]?.project_id ?? null}
              adding={addingProject()}
              onSelect={(project) => {
                addingProject.set(false);
                openProject(project);
              }}
              onAdd={openAddProject}
              addRef={(node) => {
                addProjectButton = node;
              }}
            />
            <If when={!addingProject()}>
              <TerminalToggle panel={terminal} open={bottomOpen()} />
            </If>
          </View>
        </WorkspaceHeader>
        <If when={addingProject()}>
          <AddProjectView
            registry={projects}
            recent={recent}
            form={form}
            onBack={closeAddProject}
            firstRef={(node) => {
              firstProjectAction = node;
            }}
          />
        </If>
        <View class={addingProject() ? "hidden" : "min-h-0 flex-1 flex-row"}>
          <WorkspaceRail
            section={navigation.section()}
            onInbox={() => openSection("inbox")}
            onFiles={() => openSection("files")}
            onGit={() => openSection("git")}
            onScripts={() => openSection("scripts")}
            onSettings={navigation.openSettings}
            settingsRef={(node) => {
              settingsButton = node;
            }}
          />
          <MissionInbox
            visible={inboxOpen() && sidebarOpen()}
            selected={navigation.missionId()}
            revision={boardRevision}
            onCaptain={() => {
              navigation.openCaptain();
            }}
            onMission={(id) => {
              navigation.openMission(id);
            }}
            searchRef={(node) => {
              inboxSearch = node;
            }}
          />
          <FilesSidebar
            files={files}
            visible={filesOpen() && sidebarOpen()}
            searchRef={(node) => {
              filesSearch = node;
            }}
          />
          <GitSidebar
            files={files}
            mission={navigation.missionId()}
            visible={gitOpen() && sidebarOpen()}
            searchRef={(node) => {
              gitSearch = node;
            }}
          />
          <ScriptsSidebar
            visible={scriptsOpen() && sidebarOpen()}
            preview={preview && !navigation.missionId()}
            scripts={scripts}
            treeRef={(node) => {
              scriptsTree = node;
            }}
            onPreview={() => scriptPreview.set(true)}
          />
          <View
            testID="workspace-main-pane"
            class="mb-[7px] mr-[7px] min-h-0 min-w-0 flex-1 overflow-hidden border border-workspace-outline bg-background"
            style={{ borderRadius: workspacePaneRadius }}
          >
            <ResizablePanelGroup
              axis="vertical"
              handleAccessibilityLabel="Resize terminal panel"
              handleClass="bg-border group-hover:bg-primary group-active:bg-primary"
              class="min-h-0 flex-1"
            >
              <ResizablePanel minSize={150} class="min-h-0 min-w-0">
                <View
                  class={
                    !navigation.missionId() && (inboxOpen() || scriptsOpen())
                      ? "min-h-0 flex-1"
                      : "hidden"
                  }
                >
                  <CaptainScreen
                    conversation={captain}
                    picker={captainPicker}
                    permission={{
                      mode: captainPermission.mode(),
                      pendingMode: captainPermission.pendingMode(),
                      issue: captainPermission.issue(),
                      onChange: captainPermission.change,
                    }}
                    projectScope={<ProjectsPopover registry={projects} />}
                    onboardingCard={
                      <Each of={onboardingCandidate()} key={(project) => project.project_id}>
                        {(project) => (
                          <ProjectOnboardingCard
                            project={project()}
                            permissionMode={captainPermission.mode()}
                            onOpen={(id) => {
                              navigation.openMission(id);
                              boardRevision.update((revision) => revision + 1);
                            }}
                            onDismiss={() =>
                              dismissedOnboarding.update(
                                (ids) => new Set([...ids, project().project_id]),
                              )
                            }
                          />
                        )}
                      </Each>
                    }
                    settingsOpen={navigation.settingsOpen()}
                    onOpenMission={(id) => {
                      navigation.openMission(id);
                    }}
                  />
                </View>
                <View class={navigation.missionId() ? "min-h-0 flex-1" : "hidden"}>
                  <If when={navigation.missionId()}>
                    {(id) => (
                      <MissionScreen
                        missionId={id()}
                        files={files}
                        mountHeader={mountMissionHeader}
                        onMissing={navigation.missionMissing}
                        onBoardChanged={() => boardRevision.update((revision) => revision + 1)}
                      />
                    )}
                  </If>
                </View>
                <View
                  class={
                    repositoryOpen() && !navigation.missionId()
                      ? "min-h-0 min-w-0 flex-1"
                      : "hidden"
                  }
                >
                  <FileWorkspace
                    files={files}
                    focusSearch={focusRepositorySearch}
                    git={gitOpen()}
                  />
                </View>
              </ResizablePanel>
              <ResizablePanel
                fixed
                visible={bottomOpen()}
                size={terminal.height()}
                minSize={terminalMinimum}
                maxSize={terminalMaximum}
                onResize={({ size }) => terminal.height.set(size)}
              >
                <View class={scriptPreview() ? "hidden" : "min-h-0 min-w-0 flex-1"}>
                  <TerminalPanel
                    panel={terminal}
                    fontFamily={terminalFont.family()}
                    scripts={scripts}
                  />
                </View>
                <If when={scriptPreview()}>
                  <ScriptSplitPreview onClose={closeScriptPreview} />
                </If>
              </ResizablePanel>
            </ResizablePanelGroup>
          </View>
        </View>
        <If when={!addingProject()}>
          <WorkspaceStatusBar connection={captain.link()} />
        </If>
      </View>
      <If when={navigation.settingsOpen()}>
        <SettingsPage
          onBack={() => {
            navigation.closeSettings();
            queueMicrotask(() => settingsButton?.focus());
          }}
          terminalFont={terminalFont}
        />
      </If>
      <WorkspaceRecoveryNotice model={recovery} />
    </View>
  );
}
