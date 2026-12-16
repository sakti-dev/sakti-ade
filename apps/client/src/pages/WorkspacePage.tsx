import { signal, View, type ViewRef } from "nsh";
import { ResizablePanel, ResizablePanelGroup, type TreeRef } from "nsh/base";
import { CaptainScreen } from "../domains/captain/CaptainScreen";
import type { ConversationLink } from "../domains/captain/hooks/useCaptainConversation";
import { MissionScreen } from "../domains/mission/MissionScreen";
import {
  useWorkspaceNavigation,
  type WorkspaceSection,
} from "../domains/workspace/useWorkspaceNavigation";
import { WorkspaceRail } from "../domains/workspace/WorkspaceRail";
import { WorkspaceHeader } from "../domains/workspace/WorkspaceHeader";
import { WorkspaceStatusBar } from "../domains/workspace/WorkspaceStatusBar";
import { SettingsPage } from "./SettingsPage";
import { MissionInbox } from "../domains/mission/inbox/MissionInbox";
import { ProjectTabs } from "../domains/project/ProjectTabs";
import { AddProjectView } from "~/domains/project/AddProjectView";
import { ProjectsPopover } from "~/domains/project/ProjectsPopover";
import { useAddProject } from "~/domains/project/hooks/useAddProject";
import { useRecentProjects } from "~/domains/project/hooks/useRecentProjects";
import type { Project } from "~/domains/project/projects-api";
import { useCaptainProjects } from "../domains/project/hooks/useCaptainProjects";
import { FilesSidebar } from "../domains/repository/FilesSidebar";
import { FileWorkspace } from "../domains/repository/FileWorkspace";
import { GitSidebar } from "../domains/repository/GitSidebar";
import { useRepositoryFiles } from "../domains/repository/useRepositoryFiles";
import { ContextSidebar } from "../domains/context/ContextSidebar";
import { ContextPane } from "../domains/context/ContextPane";
import { useContextNavigation } from "../domains/context/useContextNavigation";
import { captainContext, missionContext } from "../domains/context/testing/sample-context";

import { TerminalPanel, TerminalToggle } from "~/domains/terminal/TerminalPanel";
import { useTerminalFont } from "~/domains/terminal/useTerminalFont";
import { ScriptSplitPreview } from "~/domains/scripts/ScriptSplitPreview";
import { ScriptsSidebar } from "~/domains/scripts/ScriptsSidebar";
import {
  terminalMaximum,
  terminalMinimum,
  useTerminalPanel,
} from "~/domains/terminal/useTerminalPanel";

export function WorkspacePage() {
  const navigation = useWorkspaceNavigation();
  const scriptPreview = signal(false);
  const terminal = useTerminalPanel(navigation.settingsOpen, closeScriptPreview);
  const terminalFont = useTerminalFont();
  const connection = signal<ConversationLink>("loading");
  const projects = useCaptainProjects();
  const recent = useRecentProjects();
  const activeProject = signal<string | null>(null);
  const addingProject = signal(false);
  let addProjectButton: ViewRef | undefined;
  let firstProjectAction: ViewRef | undefined;
  function openProject(project: Project, replacing?: string) {
    activeProject.set(project.project_id);
    recent.opened(project, replacing);
    if (addingProject()) closeAddProject();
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
  const files = useRepositoryFiles();
  const context = useContextNavigation(navigation.missionId);
  const filesOpen = () => navigation.section() === "files";
  const gitOpen = () => navigation.section() === "git";
  const inboxOpen = () => navigation.section() === "inbox";
  const contextOpen = () => navigation.section() === "context";
  const scriptsOpen = () => navigation.section() === "scripts";
  const bottomOpen = () => terminal.visible() || scriptPreview();
  const repositoryOpen = () => filesOpen() || gitOpen();
  const contextSnapshot = () => (navigation.missionId() ? missionContext : captainContext);
  let inboxSearch: ViewRef | undefined;
  let filesSearch: ViewRef | undefined;
  let gitSearch: ViewRef | undefined;
  let contextFirst: ViewRef | undefined;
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
    queueMicrotask(() => {
      if (section === "inbox") inboxSearch?.focus();
      else if (section === "context") contextFirst?.focus();
      else if (section === "scripts") scriptsTree?.focus();
      else focusRepositorySearch();
    });
  }
  return (
    <View class="min-h-0 flex-1 bg-background">
      <View class={navigation.settingsOpen() ? "hidden" : "min-h-0 flex-1 bg-sidebar"}>
        <WorkspaceHeader>
          <View class="min-w-0 flex-row items-center gap-2">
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
            onContext={() => openSection("context")}
            onScripts={() => openSection("scripts")}
            onSettings={navigation.openSettings}
            settingsRef={(node) => {
              settingsButton = node;
            }}
          />
          <MissionInbox
            visible={inboxOpen()}
            selected={navigation.missionId()}
            onCaptain={navigation.openCaptain}
            onMission={navigation.openMission}
            searchRef={(node) => {
              inboxSearch = node;
            }}
          />
          <FilesSidebar
            files={files}
            visible={filesOpen()}
            searchRef={(node) => {
              filesSearch = node;
            }}
          />
          <GitSidebar
            files={files}
            visible={gitOpen()}
            searchRef={(node) => {
              gitSearch = node;
            }}
          />
          <View class={contextOpen() ? "min-h-0 shrink-0" : "hidden"}>
            <ContextSidebar
              snapshot={contextSnapshot()}
              navigation={context}
              firstRef={(node) => {
                contextFirst = node;
              }}
            />
          </View>
          <ScriptsSidebar
            visible={scriptsOpen()}
            treeRef={(node) => {
              scriptsTree = node;
            }}
            onPreview={() => scriptPreview.set(true)}
          />
          <View class="mb-[7px] mr-[7px] min-h-0 min-w-0 flex-1 overflow-hidden rounded-[11px] border border-workspace-outline bg-background">
            <ResizablePanelGroup
              axis="vertical"
              handleAccessibilityLabel="Resize terminal panel"
              handleClass="bg-border group-hover:bg-primary group-active:bg-primary"
              class="min-h-0 flex-1"
            >
              <ResizablePanel minSize={150} class="min-h-0 min-w-0">
                <View class={inboxOpen() || scriptsOpen() ? "min-h-0 flex-1" : "hidden"}>
                  <View class={navigation.missionId() ? "hidden" : "min-h-0 flex-1"}>
                    <CaptainScreen
                      scope={{
                        selectedIds: projects.selectedIds,
                        isAvailable: projects.isAvailable,
                        refresh: projects.refreshProjects,
                      }}
                      projectScope={<ProjectsPopover registry={projects} />}
                      onOpenMission={navigation.openMission}
                      onConnectionChange={connection.set}
                    />
                  </View>
                  <If when={navigation.missionId()}>
                    {(id) => (
                      <MissionScreen
                        missionId={id()}
                        onBack={navigation.openCaptain}
                        onMissing={navigation.missionMissing}
                      />
                    )}
                  </If>
                </View>
                <View class={repositoryOpen() ? "min-h-0 min-w-0 flex-1" : "hidden"}>
                  <FileWorkspace
                    files={files}
                    focusSearch={focusRepositorySearch}
                    git={gitOpen()}
                  />
                </View>
                <View class={contextOpen() ? "min-h-0 min-w-0 flex-1" : "hidden"}>
                  <Each of={[navigation.missionId() || "captain"]} key={(id) => id}>
                    {(id) => (
                      <ContextPane
                        snapshot={id() === "captain" ? captainContext : missionContext}
                        navigation={context}
                        onFile={(reference) => {
                          files.projectId.set(reference.project);
                          files.openFile(reference.path);
                          openSection("files");
                        }}
                      />
                    )}
                  </Each>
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
                  <TerminalPanel panel={terminal} fontFamily={terminalFont.family()} />
                </View>
                <If when={scriptPreview()}>
                  <ScriptSplitPreview onClose={closeScriptPreview} />
                </If>
              </ResizablePanel>
            </ResizablePanelGroup>
          </View>
        </View>
        <If when={!addingProject()}>
          <WorkspaceStatusBar connection={connection()} />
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
    </View>
  );
}
