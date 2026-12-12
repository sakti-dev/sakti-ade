import { mount, resource, signal, Text, View } from "nsh";
import { PlanScreen } from "./src/PlanScreen";
import { ActionButton } from "./src/ui/plan-controls";
import { checkHost } from "./src/host-connection";
import { AgentPicker, AgentsSettings } from "./src/agents/AgentPicker";
import { setAgentPicker } from "./src/missions/agent-picker";
import { MissionScreen } from "./src/missions/MissionScreen";

setAgentPicker(AgentPicker);

function Workspace() {
  const screen = signal<"plan" | "agents" | "mission">("plan");
  const missionId = signal("");
  function openMission(id: string) {
    missionId.set(id);
    screen.set("mission");
  }
  return (
    <View class="flex-1 bg-background">
      <View class={screen() === "plan" ? "flex-1" : "hidden"}>
        <PlanScreen onOpenSettings={() => screen.set("agents")} onOpenMission={openMission} />
      </View>
      <If when={screen() === "agents"}>
        <View class="flex-1">
          <View class="h-10 flex-row items-center justify-between border-b border-border px-4">
            <Text class="text-base font-semibold text-foreground">Agents</Text>
            <ActionButton label="Back to Plan" onPress={() => screen.set("plan")} />
          </View>
          <AgentsSettings />
        </View>
      </If>
      <If when={screen() === "mission"}>
        <MissionScreen missionId={missionId()} onBack={() => screen.set("plan")} />
      </If>
    </View>
  );
}

function ConnectionScreen() {
  const connection = resource(({ signal }) => checkHost(signal));
  return (
    <If when={!connection.loading() && connection() === "Host connected"} else={
      <View class="flex-1 items-center justify-center gap-4 bg-background pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)]">
        <Text class="text-2xl text-foreground">Sakti Code</Text>
        <Text class="text-foreground">
          {connection.loading() ? "Checking connection…" : connection()}
        </Text>
        <ActionButton label="Check again" disabled={connection.loading()} onPress={() => connection.refetch()} />
      </View>
    }>
      <Workspace />
    </If>
  );
}

mount(ConnectionScreen);
