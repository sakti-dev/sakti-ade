import { mount, signal, Text, View } from "nsh";
import { isAvailable as desktopWindows, Window } from "nsh/desktop";
import { ChoiceField } from "~/domains/agents/controls";
import { WorkspacePage } from "~/pages/WorkspacePage";
import { ActionButton } from "~/shared/ui/plan-controls";
import { createReleasePreview, scenarios, type Scenario } from "./release-fixtures";

const outcomes: Record<string, { label: string; next: string }> = {
  "mission-3": { label: "Simulate findings", next: "rework" },
  rework: { label: "Simulate rework", next: "rework-running" },
  "rework-running": { label: "Simulate Verify pass", next: "verified" },
  "mission-4": { label: "Simulate merge", next: "merge-conflict" },
  "merge-conflict": { label: "Simulate partial merge", next: "partial" },
  partial: { label: "Simulate merge recovery", next: "merged-cli" },
};

const initialScenario = scenarios.find(({ value }) => value === "mission-2") ?? scenarios[0];

function ReleasePreview() {
  const state = signal<{
    version: number;
    scenario: Scenario;
    data: ReturnType<typeof createReleasePreview>;
  }>({
    version: 0,
    scenario: initialScenario,
    data: createReleasePreview(initialScenario),
  });
  const permission = signal(false);
  globalThis.fetch = (input, init) => state().data.fetch(input, init);

  function select(value: string) {
    const scenario = scenarios.find((entry) => entry.value === value);
    if (!scenario) return;
    const data = createReleasePreview(scenario);
    state.update(({ version }) => ({ version: version + 1, scenario, data }));
    permission.set(data.permissionPending);
  }

  function permissionDecision(allowed: boolean) {
    state().data.changePermission(allowed);
    permission.set(false);
  }

  return (
    <View class="min-h-0 flex-1 bg-sidebar">
      <View class="flex-row flex-wrap items-center gap-2 border-b border-border px-3 py-2">
        <Text class="text-xs font-semibold text-muted-foreground">Fixture workspace</Text>
        <ChoiceField
          label="Scenario"
          items={scenarios.map(({ title, value }) => ({ title, value }))}
          value={state().scenario.value}
          disabled={false}
          onChange={select}
        />
        <If when={permission()}>
          <ActionButton label="Simulate allow once" onPress={() => permissionDecision(true)} />
          <ActionButton
            label="Simulate deny"
            variant="secondary"
            onPress={() => permissionDecision(false)}
          />
        </If>
        <If when={outcomes[state().scenario.value]}>
          {(outcome) => (
            <ActionButton label={outcome().label} onPress={() => select(outcome().next)} />
          )}
        </If>
        <ActionButton
          label="Reset scenario"
          variant="secondary"
          onPress={() => select(state().scenario.value)}
        />
      </View>
      <Each of={[state()]} key={(entry) => entry.version}>
        {(entry) => <WorkspacePage previewMission={entry().data.initialMission} />}
      </Each>
    </View>
  );
}

mount(() => (desktopWindows ? <Window id="main">{ReleasePreview}</Window> : <ReleasePreview />));
