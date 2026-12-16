import { colorScheme, Image, Text, View, windowSize, type ViewRef } from "nsh";
import { Tabs, Tab, Tree, type TreeEntry, type TreeRef } from "nsh/base";
import { SearchField } from "~/shared/ui/SearchField";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import theme from "~/theme.json";
import { projectIds, repositories } from "./testing/sample-repositories";
import type { useRepositoryFiles } from "./useRepositoryFiles";

type Files = ReturnType<typeof useRepositoryFiles>;

function folderIcon() {
  const path = "M3 6h6l2 2h10v11H3z";
  const stroke = theme.cssVars[colorScheme()]["muted-foreground"];
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="${path}" fill="none" stroke="${stroke}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
  return "data:image/svg+xml," + encodeURIComponent(svg);
}

function FileRow(props: { entry: TreeEntry; modified: boolean; onOpen: () => void }) {
  const { depth, folder, label } = props.entry;
  const kind = label.endsWith(".md") ? "M" : label.endsWith(".json") ? "{}" : "TS";
  return (
    <View
      class="min-h-7 min-w-0 flex-1 flex-row items-center gap-2 py-1 pr-1.5"
      style={{ paddingLeft: 6 + depth * 12 }}
      focusable={false}
      onPress={folder ? undefined : props.onOpen}
    >
      <View class="w-4 shrink-0 items-center">
        <If when={folder}>
          <DisclosureChevron followRow />
        </If>
      </View>
      <If
        when={folder}
        else={
          <Text
            class={`w-5 shrink-0 text-center font-mono text-xs ${kind === "TS" ? "text-primary" : "text-muted-foreground"}`}
          >
            {kind}
          </Text>
        }
      >
        <View class="w-5 shrink-0 items-center">
          <Image src={folderIcon()} fadeDuration={0} class="size-4" />
        </View>
      </If>
      <Text class="min-w-0 flex-1 truncate text-sm text-foreground">{label}</Text>
      <If when={props.modified}>
        <Text class="w-4 shrink-0 text-center text-xs text-warning" accessibilityLabel="Modified">
          M
        </Text>
      </If>
    </View>
  );
}

export function SampleProjectTabs(props: { files: Files }) {
  return (
    <Tabs
      orientation="horizontal"
      accessibilityLabel="Sample Projects"
      class="min-w-0 flex-row gap-1 rounded-lg border border-workspace-outline bg-dock p-1"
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

export function FilesSidebar(props: {
  files: Files;
  visible: boolean;
  searchRef: (node: ViewRef) => void;
}) {
  const files = props.files;
  let tree: TreeRef | undefined;
  return (
    <View
      class={props.visible ? "min-h-0 shrink-0 bg-sidebar px-2.5" : "hidden"}
      style={{ width: Math.min(305, Math.max(218, windowSize().width * 0.21)) }}
    >
      <View class="h-9 flex-row items-center justify-between px-[3px]">
        <Text class="text-sm font-semibold text-foreground">Files</Text>
        <Text class="text-xs text-muted-foreground">Sample files</Text>
      </View>
      <SearchField
        label="Search files"
        inputRef={props.searchRef}
        value={files.query()}
        onChange={files.setQuery}
      />
      <Each of={[files.projectId()]} key={(id) => id}>
        {(id) => (
          <Tree
            ref={(node) => {
              tree = node;
            }}
            accessibilityLabel={repositories[id()].name + " files"}
            items={files.tree().items}
            expanded={files.expanded()}
            selected={files.selectedPath()}
            onExpandedChange={({ expanded }) => files.setExpanded(expanded)}
            onSelectedChange={({ selected }) => files.selectPath(selected)}
            onAction={({ id }) => files.openFile(id)}
            class="mt-2 min-h-0 flex-1"
            listClass="gap-1"
            itemClass="group min-h-7 rounded-md hover:bg-muted selected:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
            empty={<Text class="px-2 py-2 text-xs text-muted-foreground">No matching files.</Text>}
            renderItem={(entry) => (
              <FileRow
                entry={entry}
                onOpen={() => {
                  files.selectPath(entry.id);
                  files.openFile(entry.id);
                  tree?.focus();
                }}
                modified={repositories[id()].files.some(
                  (file) => file.path === entry.id && "modified" in file && file.modified,
                )}
              />
            )}
          />
        )}
      </Each>
    </View>
  );
}
