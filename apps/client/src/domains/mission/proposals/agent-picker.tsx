import { Text, type JSX } from "nsh";
import type { AgentSelection } from "~/contracts/agent-selection";
type Props = { value: AgentSelection | null; onChange(value: AgentSelection | null): void };
let picker: ((props: Props) => JSX.Element) | undefined;
export function setAgentPicker(renderer: (props: Props) => JSX.Element): void {
  picker = renderer;
}
export function MissionPicker(props: Props): JSX.Element {
  return picker ? (
    picker(props)
  ) : (
    <Text class="text-sm text-muted-foreground">Agent picker not connected.</Text>
  );
}
