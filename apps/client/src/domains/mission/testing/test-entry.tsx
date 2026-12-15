// NSH test-only entry; never installed by the production bootstrap.
import { mount, signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import { ActionButton } from "~/shared/ui/plan-controls";
import { MissionProposalList } from "../proposals/MissionProposalList";
import { MissionScreen } from "../MissionScreen";
import { setAgentPicker } from "../proposals/agent-picker";
import approve from "~/fixtures/protocol/mission/approve.json";
import proposal from "~/fixtures/protocol/mission/proposal.json";
import mission from "~/fixtures/protocol/mission/mission.json";
import { selection } from "../wire";

setAgentPicker((props) => (
  <View>
    <ActionButton
      label="Select fixture Leader"
      onPress={() => {
        if (selection(approve.leader_selection)) props.onChange(approve.leader_selection);
      }}
    />
    <ActionButton label="Use default Leader" onPress={() => props.onChange(null)} />
  </View>
));
function TestEntry() {
  const active = signal<string | null>(null),
    memo = signal("");
  return (
    <View class="flex-1">
      <If
        when={active()}
        else={
          <View>
            <Input testID="plan-message" value={memo()} onChange={({ value }) => memo.set(value)} />
            <Text>{memo()}</Text>
            <Each of={mission.projects} key={(p) => p.project_id}>
              {(p) => (
                <ActionButton
                  label={"Open from " + p().name}
                  onPress={() => active.set(mission.mission_id)}
                />
              )}
            </Each>
            <MissionProposalList
              originRequestId={proposal.origin_request_id}
              onOpenMission={(id) => active.set(id)}
            />
          </View>
        }
      >
        {(id) => <MissionScreen missionId={id()} onBack={() => active.set(null)} />}
      </If>
    </View>
  );
}
mount(TestEntry);
