import { computed, Scroll, Text, View } from "nsh";
import { Button, DiffView, type DiffViewRef } from "nsh/base";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import { WorkspaceTabs } from "~/domains/workspace/WorkspaceTabs";
import { fileName, type useRepositoryFiles } from "./useRepositoryFiles";
import { MissionDiffView } from "./mission-git/MissionDiffView";

function SourceView(props: { path: string; project: string; source: string }) {
  const lines = computed(() => props.source.split("\n"));
  return (
    <>
      <View class="min-w-0 shrink-0 border-b border-workspace-outline px-4 py-2">
        <Text class="truncate text-xs text-muted-foreground">
          {props.project + " / " + props.path}
        </Text>
      </View>
      <Scroll class="min-h-0 flex-1" contentClass="px-4 py-3">
        <View selectable>
          <Each of={lines()}>
            {(source, index) => (
              <View class="min-h-5 min-w-0 flex-row items-start gap-3">
                <Text
                  accessible={false}
                  style={{ userSelect: "none" }}
                  class="w-6 shrink-0 text-right font-mono text-xs leading-5 text-muted-foreground"
                >
                  {index() + 1}
                </Text>
                <Text class="min-w-0 flex-1 font-mono text-xs leading-5 text-foreground">
                  {source()}
                </Text>
              </View>
            )}
          </Each>
        </View>
      </Scroll>
    </>
  );
}

function RepositoryDiff(props: { project: string; patch: string; path?: string; notice?: string }) {
  let diff: DiffViewRef | undefined;
  return (
    <>
      <View class="min-w-0 shrink-0 border-b border-workspace-outline px-4 py-2">
        <Text class="truncate text-xs text-muted-foreground">
          {props.project + " / " + (props.path ?? "All changes")}
        </Text>
      </View>
      <If when={props.notice}>
        <Text class="px-4 py-2 text-xs text-muted-foreground">{props.notice}</Text>
      </If>
      <DiffView
        ref={(node) => {
          diff = node;
        }}
        accessibilityLabel={props.project + " changes"}
        class="min-h-0 min-w-0 flex-1"
        patch={props.patch}
        layout="unified"
        indicators="classic"
        softWrap
        classes={{ separator: "bg-muted" }}
        renderFileHeader={(file) => (
          <Button
            accessibilityLabel={file.path}
            accessibilityDescription={`${file.added} added, ${file.deleted} removed`}
            expanded={!file.collapsed}
            onPress={() => diff?.toggleFile(file.path)}
            class="min-w-0 flex-1 flex-row items-center gap-2 border-b border-workspace-outline bg-card px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
          >
            <DisclosureChevron expanded={!file.collapsed} />
            <Text class="min-w-0 flex-1 truncate font-mono text-xs font-medium text-foreground">
              {file.oldPath ? file.oldPath + " → " + file.path : file.path}
            </Text>
            <Text class="font-mono text-xs text-connected">{"+" + file.added}</Text>
            <Text class="font-mono text-xs text-destructive">{"−" + file.deleted}</Text>
          </Button>
        )}
      />
    </>
  );
}

export function repositoryTabs(files: ReturnType<typeof useRepositoryFiles>) {
  return files.tabs().map((tab) => {
    const project = tab.projectName;
    if (tab.kind === "file")
      return {
        id: tab.id,
        label: fileName(tab.file.path),
        description: project + " / " + tab.file.path,
      };
    if (tab.kind === "mission-diff")
      return {
        id: tab.id,
        label: tab.path ? fileName(tab.path) + " (diff)" : "All changes",
        description: tab.path ? "Diff: " + project + " / " + tab.path : "All Mission changes",
      };
    const path = tab.change?.path;
    return {
      id: tab.id,
      label: path ? fileName(path) + " (diff)" : "All changes",
      description: path
        ? (tab.change?.stage === "staged" ? "Staged diff: " : "Diff: ") + project + " / " + path
        : project + " / All changes",
    };
  });
}

export function FileWorkspace(props: {
  files: ReturnType<typeof useRepositoryFiles>;
  focusSearch?: () => void;
  git?: boolean;
  embedded?: boolean;
}) {
  const files = props.files;
  return (
    <If
      when={files.activeId()}
      else={
        <View class="min-h-0 flex-1 items-center justify-center p-4">
          <Text class="text-sm text-muted-foreground">
            {!files.hasScope()
              ? "No Project open."
              : props.git
                ? "Open a change from the sidebar."
                : "Open a file from the sidebar."}
          </Text>
        </View>
      }
    >
      <View class="min-h-0 min-w-0 flex-1">
        <If when={!props.embedded}>
          <WorkspaceTabs
            items={repositoryTabs(files)}
            selected={files.activeId()}
            onSelect={files.selectTab}
            onClose={files.closeTab}
            onEmpty={() => props.focusSearch?.()}
          />
        </If>
        <Each of={files.tabs()} key={(tab) => tab.id}>
          {(entry) => {
            const tab = entry();
            const project = tab.projectName;
            return (
              <View class={tab.id === files.activeId() ? "min-h-0 min-w-0 flex-1" : "hidden"}>
                {tab.kind === "file" ? (
                  <SourceView
                    path={tab.file.path}
                    project={project}
                    source={activeSource(entry())}
                  />
                ) : tab.kind === "mission-diff" ? (
                  <MissionDiffView
                    changeId={tab.changeId}
                    filePath={tab.path}
                    projectName={project}
                    projects={files.missionGit.current()?.projects ?? []}
                  />
                ) : (
                  <RepositoryDiff
                    project={project}
                    path={tab.change?.path}
                    patch={activePatch(entry())}
                    notice={tab.notice}
                  />
                )}
              </View>
            );
          }}
        </Each>
      </View>
    </If>
  );
}

function activePatch(tab: ReturnType<ReturnType<typeof useRepositoryFiles>["tabs"]>[number]) {
  return tab.kind === "diff" ? tab.patch : "";
}

function activeSource(tab: ReturnType<ReturnType<typeof useRepositoryFiles>["tabs"]>[number]) {
  return tab.kind === "file" ? tab.file.source : "";
}
