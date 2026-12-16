import { Text } from "nsh";
import { Button, Popover } from "nsh/base";
import { ProjectScopeBar } from "./ProjectScopeBar";
import type { useCaptainProjects } from "./hooks/useCaptainProjects";

export function ProjectsPopover(props: { registry: ReturnType<typeof useCaptainProjects> }) {
  const registry = props.registry;
  return (
    <Popover
      align="end"
      offset={6}
      popupClass="w-72 rounded-xl border border-border bg-popover p-3"
      trigger={
        <Button
          accessibilityLabel="Projects"
          class="rounded-lg border border-border px-2 py-1 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
        >
          <Text class="text-xs text-foreground">
            {registry.selected().length ? `Projects (${registry.selected().length})` : "Projects"}
          </Text>
        </Button>
      }
    >
      <ProjectScopeBar
        projects={registry.projects()}
        selected={registry.selected()}
        busy={registry.projectBusy()}
        retry={registry.registryStale()}
        feedback={registry.projectNotice()}
        onSelect={registry.changeScope}
        onAdd={() => void registry.addProject()}
        onRefresh={() => void registry.refreshProjects()}
      />
    </Popover>
  );
}
