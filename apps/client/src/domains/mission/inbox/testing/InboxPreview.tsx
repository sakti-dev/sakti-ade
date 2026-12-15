import { mount, signal, Text, View, type ViewRef } from "nsh";
import { isAvailable as desktopWindows, Window } from "nsh/desktop";
import type { InboxMission } from "../inbox-model";
import { MissionInbox } from "../MissionInbox";
import { WorkspaceHeader } from "~/domains/workspace/WorkspaceHeader";
import { WorkspaceRail } from "~/domains/workspace/WorkspaceRail";
import { WorkspaceStatusBar } from "~/domains/workspace/WorkspaceStatusBar";

type SampleMission = InboxMission & { description: string };

const sampleMissions: readonly SampleMission[] = [
  {
    mission_id: "audit",
    title: "Audit log exports",
    column: "todo",
    projects: [{ name: "API" }],
    needs_attention: false,
    description: "Let workspace admins export audit events as CSV.",
  },
  {
    mission_id: "sso",
    title: "Roll out single sign-on across Desktop and the international identity service",
    column: "in_progress",
    projects: [{ name: "API" }, { name: "Desktop" }],
    needs_attention: false,
    phase: "Build",
    worktree: "mission/sso-rollout",
    description:
      "Sign in with a company identity provider in Desktop. Keep the existing email sign-in flow available.",
  },
  {
    mission_id: "sync",
    title: "Offline sync",
    column: "in_progress",
    projects: [{ name: "Desktop" }],
    needs_attention: false,
    phase: "Verify",
    description: "Queue edits while the network is unavailable and flush them on reconnect.",
  },
  {
    mission_id: "tokens",
    title: "Token rotation",
    column: "in_review",
    projects: [{ name: "API" }],
    needs_attention: true,
    attentionLabel: "Review changes →",
    description: "Rotate session tokens without interrupting active users.",
  },
  {
    mission_id: "palette",
    title: "Command palette",
    column: "done",
    projects: [{ name: "Desktop" }],
    needs_attention: false,
    description: "Open a searchable command palette from the keyboard.",
  },
  {
    mission_id: "retry",
    title: "Retry failed jobs",
    column: "done",
    projects: [{ name: "API" }],
    needs_attention: false,
    description: "Retry transient job failures with backoff.",
  },
  {
    mission_id: "cache",
    title: "Cache cleanup",
    column: "archived",
    projects: [{ name: "API" }],
    needs_attention: false,
    description: "Expire cache entries older than 24 hours.",
  },
];

function InboxPreview() {
  const selected = signal("sso");
  const mission = () => sampleMissions.find((entry) => entry.mission_id === selected());
  let search: ViewRef | undefined;
  return (
    <View class="min-h-0 flex-1 bg-sidebar">
      <WorkspaceHeader>
        <Text class="text-xs text-muted-foreground">Inbox preview</Text>
      </WorkspaceHeader>
      <View class="min-h-0 flex-1 flex-row">
        <WorkspaceRail onInbox={() => search?.focus()} />
        <MissionInbox
          sampleMissions={sampleMissions}
          selected={selected()}
          onCaptain={() => selected.set("")}
          onMission={selected.set}
          searchRef={(node) => {
            search = node;
          }}
        />
        <View class="mb-[7px] mr-[7px] min-h-0 min-w-0 flex-1 gap-3 overflow-hidden rounded-[11px] border border-workspace-outline bg-background p-4">
          <Text class="text-base font-semibold text-foreground">
            {mission()?.title ?? "Captain"}
          </Text>
          <If when={mission()}>
            {(entry) => <Text class="text-sm text-muted-foreground">{entry().description}</Text>}
          </If>
        </View>
      </View>
      <WorkspaceStatusBar connection="preview" />
    </View>
  );
}

mount(() => (desktopWindows ? <Window id="main">{InboxPreview}</Window> : <InboxPreview />));
