import { Scroll, Text, View, windowSize, type ViewRef } from "nsh";
import { Button, Tab, Tabs, Tooltip } from "nsh/base";
import type { Project } from "./projects-api";
import { ProjectGlyph } from "./ProjectGlyph";

export function ProjectTabs(props: {
  projects: Project[];
  activeId: string | null;
  adding: boolean;
  onSelect: (project: Project) => void;
  onAdd: () => void;
  addRef?: (node: ViewRef) => void;
}) {
  const projects = () => props.projects;
  return (
    <View
      testID="project-tab-strip"
      class="min-w-0 shrink flex-row items-center gap-[3px] rounded-[9px] border border-workspace-outline bg-dock p-[3px]"
      style={{ maxWidth: Math.max(140, windowSize().width * 0.4) }}
    >
      <If when={projects().length > 0}>
        <Scroll horizontal scrollbar={false} class="h-7 min-w-0 shrink">
          <Tabs
            orientation="horizontal"
            accessibilityLabel="Registered Projects"
            class="h-7 flex-row gap-[3px]"
          >
            <Each of={projects()} key={(project) => project.project_id}>
              {(project) => {
                const selected = () => !props.adding && props.activeId === project().project_id;
                return (
                  <Tab
                    selected={selected()}
                    accessibilityLabel={project().name}
                    class={
                      "relative h-7 max-w-[145px] shrink-0 flex-row items-center gap-1.5 overflow-hidden rounded-md px-2 " +
                      "focus-visible:ring-2 focus-visible:ring-ring motion-safe:transition-colors motion-safe:duration-[120ms] " +
                      (selected() ? "bg-dock" : "hover:bg-muted active:bg-muted")
                    }
                    onPress={() => props.onSelect(project())}
                  >
                    <If when={selected()}>
                      <View class="pointer-events-none absolute inset-x-0 top-0 h-3 bg-linear-to-b from-primary/20 to-transparent" />
                    </If>
                    <ProjectGlyph
                      name="repository"
                      size={13}
                      tone={selected() ? "foreground" : undefined}
                    />
                    <Text
                      class={`min-w-0 shrink truncate text-xs font-medium ${selected() ? "text-foreground" : "text-muted-foreground"}`}
                    >
                      {project().name}
                    </Text>
                    <Tooltip placement="bottom">
                      <Text class="rounded-md bg-popover px-2 py-1 text-xs text-foreground">
                        {project().root_path}
                      </Text>
                    </Tooltip>
                  </Tab>
                );
              }}
            </Each>
          </Tabs>
        </Scroll>
      </If>
      <If when={projects().length}>
        <View class="h-4 w-px shrink-0 bg-input" />
      </If>
      <Button
        ref={props.addRef}
        accessibilityLabel="Add Project"
        selected={props.adding}
        onPress={props.onAdd}
        class={
          "h-7 shrink-0 flex-row items-center justify-center gap-1.5 rounded-md hover:bg-muted selected:bg-secondary focus-visible:ring-2 focus-visible:ring-ring " +
          (projects().length ? "w-7" : "px-2")
        }
      >
        <ProjectGlyph name="plus" size={15} />
        <If when={projects().length === 0}>
          <Text class="text-xs text-foreground">Add Project</Text>
        </If>
        <Tooltip placement="bottom">
          <Text class="rounded-md bg-popover px-2 py-1 text-xs text-foreground">Add Project</Text>
        </Tooltip>
      </Button>
    </View>
  );
}
