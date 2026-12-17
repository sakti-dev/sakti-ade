import { Text, View } from "nsh";
import type { AgentSelection } from "~/contracts/agent-selection";
import type { AgentDescriptor } from "~/domains/agents/api";

export function WorkerModelMarker(props: {
  from: AgentSelection;
  to: AgentSelection;
  pending?: boolean;
  agents: readonly AgentDescriptor[];
}) {
  function label(selection: AgentSelection) {
    const config = selection.configuration;
    const agent = props.agents.find(({ agent_id }) => agent_id === config.agent_id);
    return (
      (agent?.name ?? config.agent_id) +
      " / " +
      (agent?.models.find(({ model_id }) => model_id === config.model)?.name ??
        config.model ??
        "Runtime default model")
    );
  }
  const transfer = () => props.from.configuration.agent_id !== props.to.configuration.agent_id;
  return (
    <View class="min-w-0 flex-row flex-wrap items-center gap-x-1.5 gap-y-1 px-2 py-1">
      <Text class="text-xs font-semibold text-muted-foreground">
        {transfer()
          ? props.pending
            ? "Context handoff pending"
            : "Runtime handoff"
          : props.pending
            ? "Model switch pending"
            : "Model changed"}
      </Text>
      <Text class="text-xs text-muted-foreground">{label(props.from)}</Text>
      <Text class="text-xs text-muted-foreground" accessibilityLabel="to">
        →
      </Text>
      <Text class="text-xs text-foreground">{label(props.to)}</Text>
    </View>
  );
}
