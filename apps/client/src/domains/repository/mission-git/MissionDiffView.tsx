import { Scroll, signal, Text, View } from "nsh";
import { Button, Collapsible, DiffView } from "nsh/base";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import type { ChangeVariant, MissionChange, ProjectChanges } from "./changes";

function Patch(props: { variant: ChangeVariant }) {
  const expanded = signal(true);
  const height = signal(82);
  return (
    <View class="overflow-hidden rounded-md border border-workspace-outline">
      <Collapsible
        open={expanded()}
        content={
          <If
            when={props.variant.content.kind === "text" && !!props.variant.content.patch}
            else={
              <Text class="px-3 py-2 text-xs text-muted-foreground">
                {props.variant.content.kind === "binary"
                  ? "Binary file changed."
                  : "Patch preview unavailable."}
              </Text>
            }
          >
            <DiffView
              accessibilityLabel={props.variant.title + " · " + props.variant.status + " diff"}
              patch={props.variant.content.kind === "text" ? props.variant.content.patch : ""}
              layout="unified"
              indicators="classic"
              lineHeight={20}
              softWrap
              class="shrink-0"
              style={{ height: height() }}
              onScroll={({ contentSize }) => {
                if (contentSize.height > 0)
                  height.set(Math.max(40, Math.min(400, Math.ceil(contentSize.height))));
              }}
            />
            <If when={props.variant.content.kind === "text" && props.variant.content.truncated}>
              <Text class="px-3 py-2 text-xs text-muted-foreground">Patch preview truncated.</Text>
            </If>
          </If>
        }
      >
        <Button
          expanded={expanded()}
          accessibilityLabel={props.variant.title + " · " + props.variant.status}
          class="min-h-8 flex-row items-center gap-2 bg-card px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
          onPress={() => expanded.set(!expanded())}
        >
          <DisclosureChevron expanded={expanded()} />
          <Text class="min-w-0 flex-1 truncate text-xs font-semibold text-foreground">
            {props.variant.title}
          </Text>
          <Text class="text-xs text-muted-foreground">{props.variant.status}</Text>
        </Button>
      </Collapsible>
    </View>
  );
}

function Patches(props: { file: MissionChange }) {
  return (
    <View class="gap-2">
      <Each of={props.file.variants} key={(variant) => variant.id}>
        {(variant) => <Patch variant={variant()} />}
      </Each>
    </View>
  );
}

function FileChanges(props: { file: MissionChange; expand?: boolean }) {
  const expanded = signal(props.expand ?? false);
  return (
    <Collapsible
      open={expanded()}
      content={
        <If when={expanded()}>
          <Patches file={props.file} />
        </If>
      }
    >
      <Button
        expanded={expanded()}
        accessibilityLabel={"Show changes for " + props.file.project + " / " + props.file.path}
        class="min-h-8 flex-row items-center gap-2 rounded-md bg-card px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
        onPress={() => expanded.set(!expanded())}
      >
        <DisclosureChevron expanded={expanded()} />
        <Text class="min-w-0 flex-1 truncate font-mono text-xs text-foreground">
          {props.file.path}
        </Text>
      </Button>
    </Collapsible>
  );
}

const sections = ["Integrated", "In progress"] as const;

export function MissionDiffView(props: {
  changeId: string | null;
  projects: ProjectChanges[];
  filePath?: string;
  projectName: string;
  expandFiles?: boolean;
}) {
  const file = () =>
    props.projects.flatMap((project) => project.files).find(({ id }) => id === props.changeId);
  return (
    <Scroll class="min-h-0 flex-1" contentClass="gap-3 px-4 py-3">
      <Text class="text-sm font-semibold text-foreground">{props.filePath ?? "All changes"}</Text>
      <If
        when={props.changeId !== null}
        else={
          <Each
            of={props.projects.filter(({ files }) => files.length)}
            key={(project) => project.id}
          >
            {(project) => (
              <View class="gap-2">
                <Text class="text-sm font-semibold text-foreground">{project().name}</Text>
                <Each of={sections} key={(section) => section}>
                  {(section) => (
                    <If when={project().files.some(({ group }) => group === section())}>
                      <Text class="text-xs text-muted-foreground">{section()}</Text>
                      <Each
                        of={project().files.filter(({ group }) => group === section())}
                        key={(change) => change.id}
                      >
                        {(change) => <FileChanges file={change()} expand={props.expandFiles} />}
                      </Each>
                    </If>
                  )}
                </Each>
              </View>
            )}
          </Each>
        }
      >
        <Text class="text-xs text-muted-foreground">
          {props.projectName + (file() ? " · " + file()?.group : "")}
        </Text>
        <If
          when={file()}
          else={
            <Text class="text-xs text-muted-foreground">
              This change is no longer in the current snapshot.
            </Text>
          }
        >
          {(change) => <Patches file={change()} />}
        </If>
      </If>
      <If when={props.changeId === null && !props.projects.some(({ files }) => files.length)}>
        <Text class="text-xs text-muted-foreground">No changes to show.</Text>
      </If>
    </Scroll>
  );
}
