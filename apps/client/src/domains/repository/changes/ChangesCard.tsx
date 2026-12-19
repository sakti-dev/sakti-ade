import { colorScheme, Image, Text, View } from "nsh";
import { Button } from "nsh/base";
import type { ChatDocument } from "~/domains/chat/components/ExploreRunTabs";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import theme from "~/theme.json";
import type { MissionChange, ProjectChanges } from "../mission-git/changes";
import { MissionDiffView } from "../mission-git/MissionDiffView";

const labels: Record<string, string> = {
  A: "Added",
  M: "Modified",
  D: "Deleted",
  T: "Type changed",
  U: "Unmerged",
};

function fileIcon() {
  const stroke = theme.cssVars[colorScheme()]["muted-foreground"];
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M6 4h8l4 4v12H6zM14 4v4h4m-9 4h6m-6 4h6" fill="none" stroke="${stroke}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
  return "data:image/svg+xml," + encodeURIComponent(svg);
}

export function ChangesCard(props: {
  id: string;
  projects: ProjectChanges[];
  incomplete?: boolean;
  onOpenDocument: (document: ChatDocument) => void;
}) {
  const files = () => props.projects.flatMap((project) => project.files);
  const multipleProjects = () =>
    props.projects.filter((project) => project.files.length).length > 1;

  function open(file?: MissionChange) {
    const id = props.id + ":" + (file?.id ?? "all");
    const projects = props.projects;
    props.onOpenDocument({
      id,
      title: file ? file.path.split("/").at(-1) + " (diff)" : "Changes",
      description: file && file.project + " / " + file.path,
      render: () => (
        <MissionDiffView
          changeId={file?.id ?? null}
          filePath={file?.path}
          projectName={file?.project ?? ""}
          projects={projects}
          expandFiles
        />
      ),
    });
  }

  return (
    <If when={files().length > 0 || props.incomplete}>
      <View
        class="overflow-hidden rounded-xl border border-workspace-outline bg-card"
        testID="changes-card"
      >
        <View class="min-h-10 flex-row items-center gap-2 px-3 py-1">
          <Image src={fileIcon()} fadeDuration={0} class="size-4 shrink-0" />
          <Text class="text-sm font-semibold text-foreground">Changes</Text>
          <Text class="flex-1 text-xs text-muted-foreground">
            {files().length ? files().length + (files().length === 1 ? " file" : " files") : ""}
          </Text>
          <If when={files().length > 0}>
            <Button
              class="min-h-7 rounded-md px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
              onPress={() => open()}
            >
              <Text class="text-xs font-medium text-foreground">View diff ↗</Text>
            </Button>
          </If>
        </View>
        <Each of={files()} key={(file) => file.id}>
          {(file) => (
            <Button
              class="min-h-9 min-w-0 flex-row items-center gap-2 border-t border-workspace-outline px-3 hover:bg-muted focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring"
              onPress={() => open(file())}
              accessibilityLabel={
                "View diff for " + (multipleProjects() ? file().project + " / " : "") + file().path
              }
            >
              <View class="size-5 shrink-0 items-center justify-center rounded bg-secondary">
                <Text
                  class={
                    "font-mono text-xs font-semibold " +
                    (file().mark === "A"
                      ? "text-connected"
                      : file().mark === "D"
                        ? "text-destructive"
                        : "text-primary")
                  }
                >
                  {file().mark}
                </Text>
              </View>
              <Text class="min-w-0 flex-1 truncate font-mono text-xs text-foreground">
                {(multipleProjects() ? file().project + " / " : "") + file().path}
              </Text>
              <Text class="shrink-0 text-xs text-muted-foreground">
                {labels[file().mark] ?? "Changed"}
              </Text>
              <DisclosureChevron />
            </Button>
          )}
        </Each>
        <If when={props.incomplete}>
          <Text class="px-3 py-2 text-xs text-muted-foreground">
            Some changes could not be loaded.
          </Text>
        </If>
      </View>
    </If>
  );
}
