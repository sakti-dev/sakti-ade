import { computed, Scroll, signal, Text, View, windowSize, type ViewRef } from "nsh";
import { Button, Collapsible } from "nsh/base";
import { SearchField } from "~/shared/ui/SearchField";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import { SampleProjectTabs } from "./SampleProjectTabs";
import { changes, type Change } from "./testing/sample-changes";
import { fileName, type useRepositoryFiles } from "./useRepositoryFiles";
import { MissionGitSidebar } from "./mission-git/MissionGitSidebar";

const groups = [
  { stage: "staged", label: "Staged Changes" },
  { stage: "unstaged", label: "Changes" },
] as const;

function ChangeGroup(props: {
  label: string;
  changes: readonly Change[];
  selected: string | null;
  tabId: (change: Change) => string;
  onOpen: (change: Change) => void;
}) {
  const expanded = signal(true);
  return (
    <Collapsible
      open={expanded()}
      content={
        <View class="gap-0.5">
          <Each of={props.changes} key={(change) => change.path}>
            {(change) => (
              <Button
                accessibilityLabel={props.label + ": " + change().path}
                selected={props.selected === props.tabId(change())}
                class="min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-muted selected:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
                onPress={() => props.onOpen(change())}
              >
                <Text class="min-w-0 shrink truncate text-sm text-foreground">
                  {fileName(change().path)}
                </Text>
                <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">
                  {change().path.slice(0, change().path.lastIndexOf("/"))}
                </Text>
                <Text
                  class={`w-5 shrink-0 text-right font-mono text-xs ${change().status === "A" ? "text-connected" : "text-warning"}`}
                >
                  {change().status}
                </Text>
              </Button>
            )}
          </Each>
          <If when={props.changes.length === 0}>
            <Text class="px-2 py-1 text-xs text-muted-foreground">No changes</Text>
          </If>
        </View>
      }
    >
      <Button
        accessibilityLabel={props.label}
        expanded={expanded()}
        class="min-h-8 flex-row items-center gap-2 rounded-md px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
        onPress={() => expanded.set(!expanded())}
      >
        <DisclosureChevron expanded={expanded()} />
        <Text class="flex-1 text-xs font-semibold text-foreground">{props.label}</Text>
        <Text class="w-5 text-right font-mono text-xs text-muted-foreground">
          {props.changes.length}
        </Text>
      </Button>
    </Collapsible>
  );
}

export function GitSidebar(props: {
  files: ReturnType<typeof useRepositoryFiles>;
  visible: boolean;
  searchRef: (node: ViewRef) => void;
}) {
  const files = props.files;
  const queries = signal({ api: "", desktop: "" });
  const query = () => queries()[files.projectId()];
  const all = () => changes[files.projectId()];
  const matching = computed(() => {
    const needle = query().trim().toLowerCase();
    return all().filter((change) => change.path.toLowerCase().includes(needle));
  });
  return (
    <View
      class={props.visible ? "min-h-0 shrink-0 bg-sidebar px-2.5" : "hidden"}
      style={{ width: Math.min(305, Math.max(218, windowSize().width * 0.21)) }}
    >
      <View class="h-9 flex-row items-center justify-between px-[3px]">
        <Text class="text-sm font-semibold text-foreground">Git</Text>
        <If when={files.showingSamples()}>
          <Text class="text-xs text-muted-foreground">Sample changes</Text>
        </If>
      </View>
      <If
        when={files.showingSamples()}
        else={<MissionGitSidebar files={files} searchRef={props.searchRef} />}
      >
        <SampleProjectTabs files={files} />
        <SearchField
          label="Search changes"
          inputRef={props.searchRef}
          value={query()}
          onChange={(value) => queries.set({ ...queries(), [files.projectId()]: value })}
        />
        <Button
          accessibilityLabel="View all changes"
          selected={files.activeId() === files.diffTabId(null)}
          class="mt-2 min-h-8 flex-row items-center rounded-md px-2 hover:bg-muted selected:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
          onPress={() => files.openDiff(null)}
        >
          <Text class="flex-1 text-xs font-medium text-foreground">View all changes</Text>
          <Text class="w-5 text-right font-mono text-xs text-muted-foreground">{all().length}</Text>
        </Button>
        <Scroll class="mt-1 min-h-0 flex-1">
          <If when={matching().length === 0}>
            <Text class="px-2 py-2 text-xs text-muted-foreground">No matching changes.</Text>
          </If>
          <View class={matching().length ? "gap-1" : "hidden"}>
            <Each of={[files.projectId()]} key={(id) => id}>
              {() => (
                <View class="gap-1">
                  <Each of={groups} key={(group) => group.stage}>
                    {(group) => (
                      <ChangeGroup
                        label={group().label}
                        changes={matching().filter((change) => change.stage === group().stage)}
                        selected={files.activeId()}
                        tabId={files.diffTabId}
                        onOpen={files.openDiff}
                      />
                    )}
                  </Each>
                </View>
              )}
            </Each>
          </View>
        </Scroll>
      </If>
    </View>
  );
}
