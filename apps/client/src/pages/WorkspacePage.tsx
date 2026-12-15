import { signal, View, type ViewRef } from "nsh";
import { CaptainScreen } from "../domains/captain/CaptainScreen";
import type { ConversationLink } from "../domains/captain/hooks/useCaptainConversation";
import { MissionScreen } from "../domains/mission/MissionScreen";
import { useWorkspaceNavigation } from "../domains/workspace/useWorkspaceNavigation";
import { WorkspaceRail } from "../domains/workspace/WorkspaceRail";
import { WorkspaceHeader } from "../domains/workspace/WorkspaceHeader";
import { WorkspaceStatusBar } from "../domains/workspace/WorkspaceStatusBar";
import { SettingsPage } from "./SettingsPage";
import { MissionInbox } from "../domains/mission/inbox/MissionInbox";
import { ProjectsPopover } from "../domains/project/ProjectsPopover";
import { useCaptainProjects } from "../domains/project/hooks/useCaptainProjects";

export function WorkspacePage() {
  const navigation = useWorkspaceNavigation();
  const connection = signal<ConversationLink>("loading");
  const projects = useCaptainProjects();
  let inboxSearch: ViewRef | undefined;
  return (
    <View class="min-h-0 flex-1 bg-background">
      <View class={navigation.settingsOpen() ? "hidden" : "min-h-0 flex-1 bg-sidebar"}>
        <WorkspaceHeader>
          <If when={!navigation.missionId()}>
            <ProjectsPopover registry={projects} />
          </If>
        </WorkspaceHeader>
        <View class="min-h-0 flex-1 flex-row">
          <WorkspaceRail
            onInbox={() => inboxSearch?.focus()}
            onSettings={navigation.openSettings}
          />
          <MissionInbox
            selected={navigation.missionId()}
            onCaptain={navigation.openCaptain}
            onMission={navigation.openMission}
            searchRef={(node) => {
              inboxSearch = node;
            }}
          />
          <View class="mb-[7px] mr-[7px] min-h-0 min-w-0 flex-1 overflow-hidden rounded-[11px] border border-workspace-outline bg-background">
            <View class={navigation.missionId() ? "hidden" : "min-h-0 flex-1"}>
              <CaptainScreen
                scope={{
                  selectedIds: projects.selectedIds,
                  isAvailable: projects.isAvailable,
                  refresh: projects.refreshProjects,
                }}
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
        </View>
        <WorkspaceStatusBar connection={connection()} />
      </View>
      <If when={navigation.settingsOpen()}>
        <SettingsPage onBack={navigation.closeSettings} />
      </If>
    </View>
  );
}
