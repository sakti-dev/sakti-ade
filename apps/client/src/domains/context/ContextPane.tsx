import { Scroll, signal, Text, View } from "nsh";
import { Button, Collapsible } from "nsh/base";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import type { PromptSnapshot, Reference } from "./testing/sample-context";
import type { useContextNavigation } from "./useContextNavigation";

type FileReference = Extract<Reference, { path: string }>;

function SelectableBlock(props: { text: string }) {
  return (
    <View selectable class="min-w-0 rounded-md bg-card px-3 py-2.5">
      <Text class="font-mono text-xs leading-5 text-foreground">{props.text}</Text>
    </View>
  );
}

function ExpandableDetail(props: { title: string; text: string; tool?: boolean }) {
  const expanded = signal(false);
  return (
    <Collapsible
      open={expanded()}
      content={
        <View class="pt-1">
          <SelectableBlock text={props.text} />
        </View>
      }
    >
      <Button
        accessibilityLabel={props.tool ? props.title + " JSON" : props.title}
        expanded={expanded()}
        onPress={() => expanded.set(!expanded())}
        class="min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
      >
        <DisclosureChevron expanded={expanded()} />
        <Text
          class={
            props.tool
              ? "min-w-0 flex-1 font-mono text-xs text-foreground"
              : "min-w-0 flex-1 text-sm text-foreground"
          }
        >
          {props.title}
        </Text>
        <If when={props.tool}>
          <Text class="text-xs text-muted-foreground">JSON</Text>
        </If>
      </Button>
    </Collapsible>
  );
}

export function ContextPane(props: {
  snapshot: PromptSnapshot;
  navigation: ReturnType<typeof useContextNavigation>;
  onFile?: (reference: FileReference) => void;
}) {
  const snapshot = props.snapshot;
  return (
    <Scroll
      ref={props.navigation.setScroller}
      accessibilityLabel="Prompt breakdown"
      class="min-h-0 flex-1"
      contentClass="items-center px-5 py-6"
    >
      <View class="w-full min-w-0 max-w-[830px] gap-5">
        <View class="gap-1">
          <Text role="header" accessibilityLevel={1} class="text-xl font-semibold text-foreground">
            Prompt breakdown
          </Text>
          <Text class="text-sm text-muted-foreground">
            {snapshot.role + " · " + snapshot.model + " · " + snapshot.scope}
          </Text>
        </View>
        <View class="gap-2 border-t border-workspace-outline pt-3">
          <Text role="header" accessibilityLevel={2} class="text-sm font-semibold text-foreground">
            Instructions
          </Text>
          <Text class="text-xs font-medium text-muted-foreground">System prompt</Text>
          <SelectableBlock text={snapshot.system} />
          <Text class="text-xs font-medium text-muted-foreground">{snapshot.task.title}</Text>
          <SelectableBlock text={snapshot.task.body} />
        </View>
        <View
          class="gap-2 border-t border-workspace-outline pt-3"
          onLayout={({ bounds }) => props.navigation.measure("History", bounds.origin.y)}
        >
          <Text role="header" accessibilityLevel={2} class="text-sm font-semibold text-foreground">
            History
          </Text>
          <If
            when={snapshot.history?.length}
            else={
              <Text class="text-xs text-muted-foreground">
                {snapshot.history === null ? "History is unavailable." : "No messages included."}
              </Text>
            }
          >
            <Each of={snapshot.history ?? []} key={(item) => item.id}>
              {(entry) => {
                const item = entry();
                return (
                  <View class="min-w-0 flex-row items-start gap-3 rounded-md border border-workspace-outline px-3 py-2">
                    <View class="w-20 shrink-0 gap-1">
                      <Text class="text-xs font-semibold text-foreground">{item.author}</Text>
                      <Text class="font-mono text-xs text-muted-foreground">{item.time}</Text>
                    </View>
                    <View class="min-w-0 flex-1">
                      {"tool" in item ? (
                        <ExpandableDetail
                          title={item.tool}
                          text={JSON.stringify(item.json, null, 2)}
                          tool
                        />
                      ) : (
                        <Text class="text-sm leading-5 text-foreground">{item.body}</Text>
                      )}
                    </View>
                  </View>
                );
              }}
            </Each>
          </If>
        </View>
        <View
          class="gap-1 border-t border-workspace-outline pt-3"
          onLayout={({ bounds }) => props.navigation.measure("References", bounds.origin.y)}
        >
          <Text role="header" accessibilityLevel={2} class="text-sm font-semibold text-foreground">
            References
          </Text>
          <If
            when={snapshot.references?.length}
            else={
              <Text class="text-xs text-muted-foreground">
                {snapshot.references === null
                  ? "References are unavailable."
                  : "No references included."}
              </Text>
            }
          >
            <Each of={snapshot.references ?? []} key={(reference) => reference.title}>
              {(entry) => {
                const reference = entry();
                return "path" in reference ? (
                  props.onFile ? (
                    <Button
                      accessibilityLabel={"Open reference: " + reference.title}
                      onPress={() => props.onFile?.(reference)}
                      class="min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
                    >
                      <Text class="min-w-0 flex-1 truncate text-sm text-foreground">
                        {reference.title}
                      </Text>
                      <Text class="text-sm text-muted-foreground">↗</Text>
                    </Button>
                  ) : (
                    <Text class="px-2 py-1 text-sm text-muted-foreground">{reference.title}</Text>
                  )
                ) : (
                  <ExpandableDetail title={reference.title} text={reference.body} />
                );
              }}
            </Each>
          </If>
        </View>
      </View>
    </Scroll>
  );
}
