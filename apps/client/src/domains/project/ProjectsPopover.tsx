import { signal, Text, View, type JSX } from "nsh";
import { InWindowPopover } from "~/shared/ui/InWindowPopover";
import { ProjectGlyph } from "./ProjectGlyph";
import { ProjectScopeBar } from "./ProjectScopeBar";
import type { useCaptainProjects } from "./hooks/useCaptainProjects";

function ProjectScopePopover(props: { count: number; children: JSX.Element }) {
  const open = signal(false);
  return (
    <InWindowPopover
      width={288}
      align="start"
      open={open()}
      onOpenChange={open.set}
      label="Projects"
      triggerClass="relative size-7 shrink-0 items-center justify-center rounded-md hover:bg-muted aria-expanded:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
      trigger={
        <View class="size-7 items-center justify-center">
          <ProjectGlyph name="folder" tone={props.count ? "primary" : undefined} />
          <If when={props.count}>
            <Text class="pointer-events-none absolute right-0 top-0 text-[9px] font-semibold text-primary">
              {props.count}
            </Text>
          </If>
        </View>
      }
    >
      <View class="p-3">{props.children}</View>
    </InWindowPopover>
  );
}

export function ProjectsPopover(props: { registry: ReturnType<typeof useCaptainProjects> }) {
  const registry = props.registry;
  return (
    <ProjectScopePopover count={registry.selected().length}>
      <ProjectScopeBar
        projects={registry.projects()}
        selected={registry.selected()}
        busy={registry.projectBusy()}
        retry={registry.registryStale()}
        feedback={registry.registryStale() ? registry.projectNotice() : ""}
        onSelect={registry.changeScope}
        onRefresh={() => void registry.refreshProjects()}
      />
    </ProjectScopePopover>
  );
}

export function MissionProjectsPopover(props: {
  projects: readonly { project_id: string; name: string }[];
}) {
  return (
    <ProjectScopePopover count={props.projects.length}>
      <View class="gap-1">
        <Text class="text-sm font-semibold text-foreground">Mission Projects</Text>
        <Each of={props.projects} key={(project) => project.project_id}>
          {(project) => <Text class="text-sm text-muted-foreground">{project().name}</Text>}
        </Each>
      </View>
    </ProjectScopePopover>
  );
}
