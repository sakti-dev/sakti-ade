import { Scroll, Text, View, windowSize, type ViewRef } from "nsh";
import { Button, Input } from "nsh/base";
import { ActionButton } from "~/shared/ui/plan-controls";
import type { useAddProject } from "./hooks/useAddProject";
import type { useCaptainProjects } from "./hooks/useCaptainProjects";
import type { useRecentProjects } from "./hooks/useRecentProjects";
import { ProjectGlyph } from "./ProjectGlyph";

const button =
  "rounded-md hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50 motion-safe:transition-colors motion-safe:duration-[120ms]";
const action =
  "min-h-[47px] min-w-0 flex-1 flex-row items-center gap-2.5 rounded-[9px] border border-workspace-outline bg-dock px-3 " +
  button;
const field =
  "h-[34px] min-w-0 rounded-md bg-background px-2.5 text-sm text-foreground focus-visible:ring-2 focus-visible:ring-ring";

export function AddProjectView(props: {
  registry: ReturnType<typeof useCaptainProjects>;
  form: ReturnType<typeof useAddProject>;
  recent: ReturnType<typeof useRecentProjects>;
  onBack: () => void;
  firstRef: (node: ViewRef) => void;
}) {
  const { form, registry, recent } = props;
  let urlInput: ViewRef | undefined;
  return (
    <Scroll testID="add-project-page" class="min-h-0 flex-1 bg-background">
      <View
        class="w-full max-w-[546px] self-center px-[18px] pb-12"
        style={{ paddingTop: windowSize().height < 650 ? 42 : 70 }}
      >
        <Text
          accessibilityLevel={1}
          role="header"
          class="mb-[22px] text-[26px] font-semibold text-foreground"
        >
          Add Project
        </Text>
        <View class={windowSize().width > 455 ? "flex-row gap-2" : "gap-2"}>
          <Button
            ref={props.firstRef}
            class={action}
            disabled={form.busy()}
            onPress={() => form.open()}
          >
            <ProjectGlyph name="folder" tone="primary" />
            <Text class="min-w-0 flex-1 text-sm font-medium text-foreground">
              Open Local Folder
            </Text>
            <ProjectGlyph name="right" size={13} />
          </Button>
          <Button
            class={action}
            expanded={form.showClone()}
            disabled={form.busy()}
            onPress={() => {
              form.showClone.update((shown) => !shown);
              if (form.showClone()) queueMicrotask(() => urlInput?.focus());
            }}
          >
            <ProjectGlyph name="branch" tone="primary" />
            <Text class="min-w-0 flex-1 text-sm font-medium text-foreground">
              Clone Git Repository
            </Text>
            <ProjectGlyph name="right" size={13} />
          </Button>
        </View>
        <If when={form.showClone()}>
          <View class="mt-2 gap-3 rounded-[9px] border border-workspace-outline bg-dock p-3.5">
            <View class="gap-1">
              <Text class="text-xs text-foreground">Repository URL</Text>
              <Input
                ref={(node) => {
                  urlInput = node;
                }}
                accessibilityLabel="Repository URL"
                placeholder="https://github.com/org/repo.git"
                value={form.url()}
                disabled={form.busy()}
                class={field + " border border-input"}
                onChange={({ value }) => form.url.set(value)}
                onSubmit={form.clone}
              />
            </View>
            <View class="gap-1">
              <Text class="text-xs text-foreground">Save to</Text>
              <View class="flex-row overflow-hidden rounded-md border border-input">
                <Input
                  accessibilityLabel="Save to"
                  value={form.destination()}
                  placeholder="/path/to/projects"
                  disabled={form.busy()}
                  class={field + " flex-1"}
                  onSubmit={form.clone}
                  onChange={({ value }) => form.destination.set(value)}
                />
                <Button
                  accessibilityLabel="Browse folders"
                  class={
                    "w-9 shrink-0 items-center justify-center rounded-none border-l border-input bg-muted " +
                    button
                  }
                  disabled={form.busy()}
                  onPress={() => form.browse()}
                >
                  <ProjectGlyph name="folder" />
                </Button>
              </View>
            </View>
            <View class="items-end">
              <ActionButton
                label="Clone Repository"
                disabled={!form.canClone() || form.busy()}
                onPress={form.clone}
              />
            </View>
          </View>
        </If>
        <If when={form.folderError() || registry.projectNotice()}>
          <Text accessibilityLiveRegion="polite" class="mt-3 text-xs text-muted-foreground">
            {form.folderError() || registry.projectNotice()}
          </Text>
        </If>
        <If when={registry.registryStale()}>
          <View class="mt-2 items-start">
            <ActionButton
              label="Reload Projects"
              variant="secondary"
              disabled={form.busy()}
              onPress={registry.refreshProjects}
            />
          </View>
        </If>
        <If when={recent.entries().length > 0}>
          <View class="mt-7">
            <Text
              role="header"
              accessibilityLevel={2}
              class="mb-2 text-xs font-semibold text-muted-foreground"
            >
              Recent Projects
            </Text>
            <Each of={recent.entries()} key={(project) => project.project_id}>
              {(project, index) => (
                <View class="px-2">
                  <If when={index() > 0}>
                    <View class="h-px bg-workspace-outline" />
                  </If>
                  <View class="min-w-0 flex-row items-center gap-1">
                    <Button
                      accessibilityLabel={"Open " + project().name}
                      disabled={form.busy()}
                      class={"min-w-0 flex-1 flex-row items-center gap-2.5 py-2 " + button}
                      onPress={() =>
                        form.open({ path: project().root_path, recentId: project().project_id })
                      }
                    >
                      <ProjectGlyph name="folder" />
                      <View class="min-w-0 flex-1 gap-0.5">
                        <Text class="truncate text-sm font-semibold text-foreground">
                          {project().name}
                        </Text>
                        <Text class="truncate text-xs text-muted-foreground">
                          {project().root_path}
                        </Text>
                      </View>
                    </Button>
                    <If when={registry.missingRecent() === project().project_id}>
                      <ActionButton
                        label="Locate Folder"
                        variant="secondary"
                        disabled={form.busy()}
                        onPress={() => form.browse(project())}
                      />
                    </If>
                    <Button
                      accessibilityLabel={"Remove " + project().name + " from Recents"}
                      class={"size-7 shrink-0 items-center justify-center " + button}
                      onPress={() => recent.remove(project().project_id)}
                    >
                      <ProjectGlyph name="close" />
                    </Button>
                  </View>
                </View>
              )}
            </Each>
          </View>
        </If>
        <Button class={"mt-5 self-start px-2 py-1.5 " + button} onPress={props.onBack}>
          <Text class="text-xs text-muted-foreground">Back to workspace</Text>
        </Button>
      </View>
    </Scroll>
  );
}
