import { Text, View } from "nsh";
import { Tab, Tabs } from "nsh/base";
import { projectIds, repositories } from "./testing/sample-repositories";
import type { useRepositoryFiles } from "./useRepositoryFiles";

export function SampleProjectTabs(props: { files: ReturnType<typeof useRepositoryFiles> }) {
  return (
    <Tabs
      orientation="horizontal"
      accessibilityLabel="Sample Projects"
      class="mb-2 min-w-0 flex-row gap-1 rounded-lg border border-workspace-outline bg-dock p-1"
    >
      <Each of={projectIds} key={(id) => id}>
        {(id) => (
          <Tab
            selected={props.files.projectId() === id()}
            class="relative h-7 justify-center overflow-hidden rounded-md px-3 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring selected:bg-selected"
            onPress={() => props.files.projectId.set(id())}
          >
            <If when={props.files.projectId() === id()}>
              <View class="pointer-events-none absolute inset-x-1 top-0 h-px bg-linear-to-r from-transparent via-primary/40 to-transparent" />
            </If>
            <Text class="text-xs font-medium text-foreground">{repositories[id()].name}</Text>
          </Tab>
        )}
      </Each>
    </Tabs>
  );
}
