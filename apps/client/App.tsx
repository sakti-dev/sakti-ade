import { mount, resource, Text, View } from "nsh";
import { PlanScreen } from "./src/PlanScreen";
import { ActionButton } from "./src/ui/plan-controls";
import { checkHost } from "./src/host-connection";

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
      <PlanScreen />
    </If>
  );
}

mount(ConnectionScreen);
