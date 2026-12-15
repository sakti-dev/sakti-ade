// Test-only entry: nsh/test supplies the frozen GET/POST responses via its fake network.
import { mount, signal, Scroll, View } from "nsh";
import { BuildPanel } from "../BuildPanel";
import { ActionButton } from "~/shared/ui/plan-controls";
import frozen from "~/fixtures/protocol/build/preview.json";

function FixtureApp() {
  const showing = signal(true);
  return (
    <Scroll class="flex-1 bg-background">
      <If
        when={showing()}
        else={<ActionButton label="Reopen Mission" onPress={() => showing.set(true)} />}
      >
        <View>
          <BuildPanel missionId={frozen.mission_id} />
          <ActionButton label="Leave Mission" onPress={() => showing.set(false)} />
        </View>
      </If>
    </Scroll>
  );
}
mount(FixtureApp);
