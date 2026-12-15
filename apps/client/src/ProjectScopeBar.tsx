import { List, signal, Text, View } from "nsh";
import { scopeLimit, type Project } from "./projects-api";
import { ActionButton, ProjectOption } from "./shared/ui/plan-controls";

export function ProjectScopeBar(props: {
  projects: Project[];
  selected: Project[];
  busy: boolean;
  retry: boolean;
  feedback: string;
  onAdd: () => void;
  onRefresh: () => void;
  onSelect: (project: Project, checked: boolean) => void;
}) {
  const expanded = signal(false);
  // Never silently drop a missing Project from a draft after a registry refresh.
  // Keep a no-longer-registered selection available here for explicit removal.
  const choices = () => [
    ...props.projects,
    ...props.selected.filter(
      (selected) => !props.projects.some((known) => known.project_id === selected.project_id),
    ),
  ];
  return (
    <View class="gap-1">
      <View class="flex-row flex-wrap items-center gap-2">
        <ActionButton label="Add Project" disabled={props.busy} onPress={props.onAdd} />
        <ActionButton
          label={expanded() ? "Hide Projects" : "Choose Projects"}
          onPress={() => expanded.set(!expanded())}
        />
        <If when={props.retry}>
          <ActionButton label="Reload Projects" disabled={props.busy} onPress={props.onRefresh} />
        </If>
      </View>
      <Text class="text-sm text-muted-foreground">
        {props.selected.length
          ? "Selected: " + props.selected.map((project) => project.name).join(", ")
          : "No Projects selected"}
      </Text>
      <If when={expanded()}>
        <If
          when={choices().length > 0}
          else={
            <Text class="text-sm text-muted-foreground">
              Add a Project to include committed source.
            </Text>
          }
        >
          <List
            each={choices()}
            keyExtractor={(project) => project.project_id}
            estimatedItemSize={40}
            class="h-32"
          >
            {(project) => (
              <ProjectOption
                name={project().name}
                path={project().root_path}
                checked={props.selected.some((entry) => entry.project_id === project().project_id)}
                disabled={
                  props.selected.length >= scopeLimit &&
                  !props.selected.some((entry) => entry.project_id === project().project_id)
                }
                onChange={(checked) => props.onSelect(project(), checked)}
              />
            )}
          </List>
        </If>
      </If>
      <If when={!!props.feedback}>
        <Text class="text-sm text-muted-foreground">{props.feedback}</Text>
      </If>
    </View>
  );
}
