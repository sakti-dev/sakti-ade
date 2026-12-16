// NSH test-only entry; never installed by the production bootstrap.
import { mount, signal, Text, View } from "nsh";
import { Input } from "nsh/base";
import { ActionButton } from "~/shared/ui/plan-controls";
import { MissionProposalList } from "../proposals/MissionProposalList";
import { MissionScreen } from "../MissionScreen";
import proposal from "~/fixtures/protocol/mission/proposal.json";
import mission from "~/fixtures/protocol/mission/mission.json";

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
        {(id) => (
          <View class="min-h-0 flex-1">
            <ActionButton label="Back to Plan" onPress={() => active.set(null)} />
            <MissionScreen missionId={id()} />
          </View>
        )}
      </If>
    </View>
  );
}
mount(TestEntry);
