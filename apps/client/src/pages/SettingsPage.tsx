import { createMotion, Text, View } from "nsh";
import { AgentsSettings } from "../domains/agents/AgentPicker";
import { ActionButton } from "../shared/ui/plan-controls";
import { TerminalFontSettings } from "~/domains/terminal/TerminalFontSettings";
import type { useTerminalFont } from "~/domains/terminal/useTerminalFont";

export function SettingsPage(props: {
  onBack: () => void;
  terminalFont: ReturnType<typeof useTerminalFont>;
}) {
  const entrance = createMotion({ enter: "fadeIn", duration: 150 });
  return (
    <View class="min-h-0 flex-1 bg-background" style={entrance.style}>
      <View class="h-10 flex-row items-center justify-between gap-3 border-b border-border bg-sidebar px-4">
        <Text class="text-sm font-semibold text-foreground">Sakti</Text>
        <ActionButton label="Back to workspace" onPress={props.onBack} />
      </View>
      <TerminalFontSettings font={props.terminalFont} />
      <View class="border-b border-border px-4 py-3">
        <Text class="text-lg font-semibold text-foreground">Providers</Text>
      </View>
      <AgentsSettings />
    </View>
  );
}
