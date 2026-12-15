import { mount, resource, Text, View } from "nsh";
import { isAvailable as desktopWindows, Window } from "nsh/desktop";
import { ActionButton } from "./src/ui/plan-controls";
import { checkHost } from "./src/host-connection";
import { AgentPicker } from "./src/agents/AgentPicker";
import { setAgentPicker } from "./src/missions/agent-picker";
import { WorkspacePage } from "./src/pages/WorkspacePage";

setAgentPicker(AgentPicker);

function ConnectionScreen() {
  const connection = resource(({ signal }) => checkHost(signal));
  return (
    <If when={!connection.loading() && connection() === "Host connected"} else={
      <View class="flex-1 items-center justify-center gap-4 bg-background pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)]">
        <Text class="text-2xl text-foreground">Sakti</Text>
        <Text class="text-foreground">
          {connection.loading() ? "Checking connection…" : connection()}
        </Text>
        <ActionButton label="Check again" disabled={connection.loading()} onPress={() => connection.refetch()} />
      </View>
    }>
      <WorkspacePage />
    </If>
  );
}

mount(() => desktopWindows
  ? <Window id="main">
      {ConnectionScreen}
    </Window>
  : <ConnectionScreen />);
