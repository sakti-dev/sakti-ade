import { computed, Scroll, signal, Text, View, type ViewRef } from "nsh";
import { Button, Collapsible } from "nsh/base";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import { SearchField } from "~/shared/ui/SearchField";
import { fileName, type useRepositoryFiles } from "../useRepositoryFiles";
import { type MissionChange, workerCount } from "./changes";

const labels = ["Integrated", "In progress"] as const;
type Files = ReturnType<typeof useRepositoryFiles>;

function ChangeGroup(props: { label: string; changes: MissionChange[]; files: Files }) {
  const expanded = signal(true);
  return (
    <Collapsible
      open={expanded()}
      content={
        <View class="gap-0.5">
          <Each of={props.changes} key={(change) => change.id}>
            {(change) => (
              <Button
                accessibilityLabel={change().project + " / " + change().path}
                selected={props.files.activeId() === props.files.missionDiffTabId(change())}
                class="min-h-7 flex-row items-center gap-2 rounded-md px-2 hover:bg-muted selected:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
                onPress={() => props.files.openMissionDiff(change())}
              >
                <Text
                  class={
                    change().mark === "A"
                      ? "w-3 text-xs text-connected"
                      : "w-3 text-xs text-muted-foreground"
                  }
                >
                  {change().mark}
                </Text>
                <Text class="min-w-0 flex-1 truncate text-xs text-foreground">
                  {fileName(change().path)}
                </Text>
                <If when={workerCount(change()) > 1}>
                  <Text class="text-xs text-muted-foreground">
                    {workerCount(change()) + " Workers"}
                  </Text>
                </If>
              </Button>
            )}
          </Each>
        </View>
      }
    >
      <Button
        accessibilityLabel={props.label}
        expanded={expanded()}
        class="min-h-7 flex-row items-center gap-2 rounded-md bg-card px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
        onPress={() => expanded.set(!expanded())}
      >
        <DisclosureChevron expanded={expanded()} />
        <Text class="flex-1 text-xs font-semibold text-foreground">{props.label}</Text>
        <Text class="w-5 text-right font-mono text-xs text-muted-foreground">
          {props.changes.length}
        </Text>
      </Button>
    </Collapsible>
  );
}

export function MissionGitSidebar(props: { files: Files; searchRef: (node: ViewRef) => void }) {
  const files = props.files;
  const git = files.missionGit;
  const count = () =>
    git.current()?.projects.reduce((total, project) => total + project.files.length, 0) ?? 0;
  const projects = computed(() => {
    const query = git.query().trim().toLowerCase();
    return (git.current()?.projects ?? []).map((project) => ({
      ...project,
      files: project.files.filter(
        (file) =>
          !query ||
          (project.name + " " + file.path).toLowerCase().includes(query) ||
          file.variants.some(({ title }) => title.toLowerCase().includes(query)),
      ),
    }));
  });
  return (
    <>
      <SearchField
        label="Search changes"
        inputRef={props.searchRef}
        value={git.query()}
        onChange={git.setQuery}
      />
      <If when={count() > 0}>
        <Button
          accessibilityLabel="View all changes"
          selected={files.activeId() === files.missionDiffTabId(null)}
          class="mt-2 min-h-8 flex-row items-center rounded-md px-2 hover:bg-muted selected:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
          onPress={() => files.openMissionDiff(null)}
        >
          <Text class="flex-1 text-xs font-medium text-foreground">View all changes</Text>
          <Text class="w-5 text-right font-mono text-xs text-muted-foreground">{count()}</Text>
        </Button>
      </If>
      <Scroll class="mt-1 min-h-0 flex-1">
        <If when={!git.current() || git.error()}>
          <Text class="px-2 py-2 text-xs text-muted-foreground">
            {git.error() ?? "Loading Mission changes…"}
          </Text>
        </If>
        <If when={git.current()?.incomplete}>
          <Text class="px-2 py-2 text-xs text-muted-foreground">
            Some Worker changes could not be listed.
          </Text>
        </If>
        <If
          when={
            !!git.query().trim() && count() > 0 && !projects().some(({ files }) => files.length)
          }
        >
          <Text class="px-2 py-2 text-xs text-muted-foreground">No matching changes.</Text>
        </If>
        <Each of={projects()} key={(project) => project.id}>
          {(project) => (
            <View class="mb-2 gap-1">
              <If when={projects().length > 1}>
                <Text class="px-2 pt-2 text-xs font-semibold text-foreground">
                  {project().name}
                </Text>
              </If>
              <If when={project().status !== "ready" || project().incomplete}>
                <Text class="px-2 py-1 text-xs text-muted-foreground">
                  {project().status === "not_ready"
                    ? git.current()?.onboarding
                      ? "There’s no active onboarding draft."
                      : "Mission worktree hasn’t been prepared."
                    : project().status === "unavailable"
                      ? "Mission worktree unavailable."
                      : "Some changes could not be read."}
                </Text>
              </If>
              <If
                when={
                  project().status === "ready" &&
                  !project().incomplete &&
                  !git.query().trim() &&
                  !project().files.length
                }
              >
                <Text class="px-2 py-1 text-xs text-muted-foreground">No changes yet.</Text>
              </If>
              <Each of={labels} key={(label) => label}>
                {(label) => (
                  <If when={project().files.some((change) => change.group === label())}>
                    <ChangeGroup
                      label={label()}
                      changes={project().files.filter((change) => change.group === label())}
                      files={files}
                    />
                  </If>
                )}
              </Each>
            </View>
          )}
        </Each>
      </Scroll>
    </>
  );
}
