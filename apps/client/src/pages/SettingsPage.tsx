import { createMotion, Scroll, signal, Text, View } from "nsh";
import { AgentsSettings } from "~/domains/agents/AgentPicker";
import { SettingsSidebar, type SettingsSection } from "~/domains/settings/SettingsSidebar";
import { SkillsSettings } from "~/domains/settings/skills/SkillsSettings";
import { TerminalFontSettings } from "~/domains/terminal/TerminalFontSettings";
import type { useTerminalFont } from "~/domains/terminal/useTerminalFont";
import { WorkspaceHeader } from "~/domains/workspace/WorkspaceHeader";

export function SettingsPage(props: {
  onBack: () => void;
  terminalFont: ReturnType<typeof useTerminalFont>;
}) {
  const entrance = createMotion({ enter: "fadeIn", duration: 150 });
  const section = signal<SettingsSection>("providers");

  return (
    <View class="min-h-0 flex-1 bg-sidebar" style={entrance.style}>
      <WorkspaceHeader subtitle="Settings" />
      <View class="min-h-0 flex-1 flex-row">
        <SettingsSidebar section={section()} onChange={section.set} onBack={props.onBack} />
        <View
          testID="settings-pane"
          class="mb-[7px] mr-[7px] min-h-0 min-w-0 flex-1 overflow-hidden rounded-[11px] border border-workspace-outline bg-background"
        >
          <View class={section() === "providers" ? "min-h-0 flex-1" : "hidden"}>
            <AgentsSettings />
          </View>
          <If when={section() === "skills"}>
            <SkillsSettings />
          </If>
          <View class={section() === "terminal" ? "min-h-0 flex-1" : "hidden"}>
            <Scroll class="flex-1">
              <View class="mx-auto w-full max-w-[1036px] gap-4 px-5 py-6">
                <Text class="text-xl font-semibold text-foreground">Terminal</Text>
                <TerminalFontSettings font={props.terminalFont} />
              </View>
            </Scroll>
          </View>
        </View>
      </View>
    </View>
  );
}
