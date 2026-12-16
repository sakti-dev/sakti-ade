import { signal, Text, View } from "nsh";
import { InWindowPopover } from "~/shared/ui/InWindowPopover";
import { ProjectGlyph } from "./ProjectGlyph";
import { ProjectScopeBar } from "./ProjectScopeBar";
import type { useCaptainProjects } from "./hooks/useCaptainProjects";

export function ProjectsPopover(props: { registry: ReturnType<typeof useCaptainProjects> }) {
  const registry = props.registry;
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
          <ProjectGlyph name="folder" tone={registry.selected().length ? "primary" : undefined} />
          <If when={registry.selected().length}>
            <Text class="pointer-events-none absolute right-0 top-0 text-[9px] font-semibold text-primary">
              {registry.selected().length}
            </Text>
          </If>
        </View>
      }
    >
      <View class="p-3">
        <ProjectScopeBar
          projects={registry.projects()}
          selected={registry.selected()}
          busy={registry.projectBusy()}
          retry={registry.registryStale()}
          feedback={registry.registryStale() ? registry.projectNotice() : ""}
          onSelect={registry.changeScope}
          onRefresh={() => void registry.refreshProjects()}
        />
      </View>
    </InWindowPopover>
  );
}
