// NSH test-only entry; never installed by the production bootstrap.
import { mount, signal, Text, View } from "nsh";
import { ActionButton, MessageInput } from "../ui/plan-controls";
import { MissionProposalList } from "./MissionProposalList";
import { MissionScreen } from "./MissionScreen";
import { setAgentPicker } from "./agent-picker";
import approve from "../../../../tests/fixtures/protocol/mission/approve.json";
import proposal from "../../../../tests/fixtures/protocol/mission/proposal.json";
import mission from "../../../../tests/fixtures/protocol/mission/mission.json";
import { selection } from "./wire";

setAgentPicker(props=><View>
  <ActionButton label="Select fixture Leader" onPress={()=>{if (selection(approve.leader_selection)) props.onChange(approve.leader_selection);}}/>
  <ActionButton label="Use default Leader" onPress={()=>props.onChange(null)}/>
</View>);
function TestEntry() {
  const active=signal<string|null>(null), memo=signal("");
  return <View class="flex-1"><If when={active()} else={<View>
    <MessageInput value={memo()} onChange={v=>memo.set(v)} onSubmit={()=>{}} /><Text>{memo()}</Text>
    <Each of={mission.projects} key={p=>p.project_id}>{p=>
      <ActionButton label={"Open from " + p().name} onPress={()=>active.set(mission.mission_id)}/>}</Each>
    <MissionProposalList originRequestId={proposal.origin_request_id} onOpenMission={id=>active.set(id)} />
  </View>}>{id=><MissionScreen missionId={id()} onBack={()=>active.set(null)}/>}</If></View>;
}
mount(TestEntry);
