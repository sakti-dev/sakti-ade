import { colorScheme, Image, Text, View, windowSize, type ViewRef } from "nsh";
import { Tab, Tabs, Tree, type TreeEntry, type TreeRef } from "nsh/base";
import { SearchField } from "~/shared/ui/SearchField";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import theme from "~/theme.json";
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
  const kind = label.endsWith(".md")
    ? "M"
    : label.endsWith(".json")
      ? "{}"
      : label.endsWith(".ts") || label.endsWith(".tsx")
        ? "TS"
        : "·";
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
        <If when={files.showingSamples()}>
          <Text class="text-xs text-muted-foreground">Sample files</Text>
        </If>
      </View>
      <If when={files.fileProjects().length > 1}>
        <Tabs
          orientation="horizontal"
          accessibilityLabel={files.showingSamples() ? "Sample Projects" : "Mission Projects"}
          class="mb-2 min-w-0 flex-row flex-wrap gap-x-2"
        >
          <Each of={files.fileProjects()} key={(project) => project.id}>
            {(project) => (
              <Tab
                accessibilityLabel={
                  files.showingSamples() ? project().name : project().name + " worktree"
                }
                selected={files.fileProjectId() === project().id}
                class="min-h-7 justify-center border-b border-transparent px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring selected:border-primary"
                onPress={() => files.selectFileProject(project().id)}
              >
                <Text
                  class={
                    files.fileProjectId() === project().id
                      ? "text-xs font-medium text-foreground"
                      : "text-xs text-muted-foreground"
                  }
                >
                  {project().name}
                </Text>
              </Tab>
            )}
          </Each>
        </Tabs>
      </If>
      <If when={files.hasScope()}>
        <SearchField
          label="Search files"
          inputRef={props.searchRef}
          value={files.fileQuery()}
          onChange={files.setFileQuery}
        />
      </If>
      <If when={files.fileError()}>
        {(message) => <Text class="px-2 pt-2 text-xs text-destructive">{message()}</Text>}
      </If>
      <If when={files.incomplete()}>
        <Text class="px-2 pt-2 text-xs text-muted-foreground">Some files could not be listed.</Text>
      </If>
      <If
        when={files.fileNotice()}
        else={
          <Each of={[files.fileProjectId()]} key={(id) => id}>
            {() => (
              <Tree
                ref={(node) => {
                  tree = node;
                }}
                accessibilityLabel={files.fileProjectName() + " files"}
                items={files.tree().items}
                expanded={files.expanded()}
                selected={files.selectedPath()}
                onExpandedChange={({ expanded }) => files.setExpanded(expanded)}
                onSelectedChange={({ selected }) => files.selectPath(selected)}
                onAction={({ id }) => files.openFile(id)}
                class="mt-2 min-h-0 flex-1"
                listClass="gap-1"
                itemClass="group min-h-7 rounded-md hover:bg-muted selected:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
                empty={
                  <Text class="px-2 py-2 text-xs text-muted-foreground">No matching files.</Text>
                }
                renderItem={(entry) => (
                  <FileRow
                    entry={entry}
                    onOpen={() => {
                      files.selectPath(entry.id);
                      files.openFile(entry.id);
                      tree?.focus();
                    }}
                    modified={files.modified(entry.id)}
                  />
                )}
              />
            )}
          </Each>
        }
      >
        {(message) => <Text class="px-2 py-2 text-xs text-muted-foreground">{message()}</Text>}
      </If>
    </View>
  );
}
