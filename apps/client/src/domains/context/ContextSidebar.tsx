import { Text, View, windowSize, type ViewRef } from "nsh";
import { Tab, Tabs } from "nsh/base";
import { contextSections, type useContextNavigation } from "./useContextNavigation";
import type { PromptSnapshot } from "./testing/sample-context";

export function ContextSidebar(props: {
  snapshot: PromptSnapshot;
  navigation: ReturnType<typeof useContextNavigation>;
  firstRef: (node: ViewRef) => void;
}) {
  return (
    <View
      class="min-h-0 shrink-0 gap-2 bg-sidebar px-2.5"
      style={{ width: Math.min(305, Math.max(218, windowSize().width * 0.21)) }}
    >
      <View class="h-9 flex-row items-center justify-between px-[3px]">
        <Text class="text-sm font-semibold text-foreground">Context</Text>
        <Text class="text-xs text-muted-foreground">Sample data</Text>
      </View>
      <Tabs orientation="vertical" accessibilityLabel="Prompt sections" class="gap-1">
        <Each of={contextSections} key={(label) => label}>
          {(label) => (
            <Tab
              ref={label() === "Instructions" ? props.firstRef : undefined}
              accessibilityLabel={label()}
              selected={props.navigation.section() === label()}
              onPress={() => props.navigation.jump(label())}
              class="min-h-8 flex-row items-center gap-2 rounded-md px-2.5 hover:bg-muted selected:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
            >
              <Text class="flex-1 text-sm text-foreground">{label()}</Text>
              <If when={label() !== "Instructions"}>
                <Text class="text-right font-mono text-xs text-muted-foreground">
                  {label() === "History"
                    ? (props.snapshot.history?.length ?? "—")
                    : (props.snapshot.references?.length ?? "—")}
                </Text>
              </If>
            </Tab>
          )}
        </Each>
      </Tabs>
    </View>
  );
}
