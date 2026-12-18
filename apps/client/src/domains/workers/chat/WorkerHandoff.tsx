import { cleanup, effect, Scroll, signal, Text, untracked, View } from "nsh";
import { Button, Collapsible } from "nsh/base";
import { ChatMarkdown } from "~/domains/chat/components/ChatMarkdown";
import type { ChatDocument } from "~/domains/chat/components/ExploreRunTabs";
import type { ReferenceScope } from "~/domains/mission/specify/references";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import { loadHandoff } from "./api";
import type { Assignment } from "./handoff";
import type { WorkerTarget } from "./wire";

const purpose = {
  acceptance_criteria: "Acceptance criteria",
  implementation_plan: "Implementation plan",
  context: "Supporting context",
};

export function useWorkerHandoff(props: {
  target: WorkerTarget;
  visible: boolean;
  started: boolean;
  projects: ReferenceScope["projects"];
}) {
  const owner = new AbortController();
  cleanup(() => owner.abort());
  const state = signal<Assignment | "loading" | "failed" | null>("loading");
  let loading = false;

  async function load() {
    if (loading || owner.signal.aborted) return;
    loading = true;
    state.set("loading");
    try {
      const value = await loadHandoff(props.target, props.projects, owner.signal);
      if (!owner.signal.aborted) state.set(value);
    } catch {
      if (!owner.signal.aborted) state.set("failed");
    } finally {
      loading = false;
    }
  }
  effect(() => {
    const started = props.started;
    const previous = untracked(state);
    if (
      props.visible &&
      props.projects.length &&
      (typeof previous === "string" || (started && previous === null))
    )
      void untracked(load);
  });
  const assignment = () => {
    const value = state();
    return value && typeof value === "object" ? value : null;
  };
  return { state, assignment, load };
}

export function WorkerHandoff(props: {
  target: WorkerTarget;
  projects: ReferenceScope["projects"];
  onOpenDocument: (document: ChatDocument) => void;
  handoff: ReturnType<typeof useWorkerHandoff>;
}) {
  const { state, assignment, load } = props.handoff;
  const expanded = signal(false);

  function projectName(id: string) {
    return props.projects.find(({ project_id }) => project_id === id)?.name ?? "Project";
  }

  function openDocument(
    id: string,
    title: string,
    version: string,
    text: string,
    markdown: boolean,
  ) {
    props.onOpenDocument({
      id: "worker-handoff:" + props.target.attempt + ":" + id,
      title,
      description: version,
      render: () => (
        <Scroll class="min-h-0 flex-1">
          <View class="w-full max-w-[890px] self-center gap-3 p-4">
            <Text class="text-sm font-semibold text-foreground">{title}</Text>
            <Text class="font-mono text-xs text-muted-foreground">{version}</Text>
            {markdown ? (
              <ChatMarkdown markdown={text} streaming={false} />
            ) : (
              <View selectable>
                <Text class="font-mono text-sm text-foreground">{text}</Text>
              </View>
            )}
          </View>
        </Scroll>
      ),
    });
  }

  function specification(assignment: Assignment) {
    const appendix = assignment.project_scope;
    openDocument(
      "specification",
      "Approved specification",
      "Revision " + assignment.specification_revision,
      [assignment.specification, appendix].filter(Boolean).join("\n\n---\n\n"),
      true,
    );
  }

  return (
    <View class="w-full max-w-[890px] self-center pb-3 pt-2">
      <If
        when={assignment()}
        else={
          <If
            when={state() !== "loading"}
            else={<Text class="text-xs text-muted-foreground">Loading Leader handoff…</Text>}
          >
            <View class="flex-row flex-wrap items-center gap-2">
              <Text class="text-xs text-muted-foreground">
                {state() === "failed"
                  ? "Could not load Leader handoff."
                  : "No saved Leader handoff."}
              </Text>
              <Button
                class="rounded-md px-2 py-1 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
                onPress={() => void load()}
              >
                <Text class="text-xs text-foreground">Reload handoff</Text>
              </Button>
            </View>
          </If>
        }
      >
        {(item) => (
          <View class="overflow-hidden rounded-lg border border-workspace-outline bg-card">
            <Collapsible
              open={expanded()}
              content={
                <View class="gap-3 border-t border-workspace-outline px-3 py-3">
                  <View class="gap-1">
                    <Text class="text-xs font-semibold text-muted-foreground">Scope</Text>
                    <Text class="text-sm text-foreground">{projectName(item().project_id)}</Text>
                    <If when={item().project_scope}>
                      {(markdown) => <ChatMarkdown markdown={markdown()} streaming={false} />}
                    </If>
                    <Each
                      of={item().requirements.constraints.map((text, index) => ({ text, index }))}
                      key={({ index }) => index}
                    >
                      {(row) => <Text class="text-sm text-foreground">{row().text}</Text>}
                    </Each>
                  </View>
                  <View class="gap-1">
                    <Text class="text-xs font-semibold text-muted-foreground">
                      Acceptance criteria
                    </Text>
                    <If
                      when={item().requirements.acceptance_criteria.length > 0}
                      else={
                        <Text class="text-sm text-foreground">See the approved specification.</Text>
                      }
                    >
                      <Each
                        of={item().requirements.acceptance_criteria.map((text, index) => ({
                          text,
                          index,
                        }))}
                        key={({ index }) => index}
                      >
                        {(row) => <Text class="text-sm text-foreground">{row().text}</Text>}
                      </Each>
                    </If>
                  </View>
                  <View class="gap-1">
                    <Text class="text-xs font-semibold text-muted-foreground">Dependencies</Text>
                    <Text class="text-sm text-foreground">
                      {item().depends_on.join(", ") || "None"}
                    </Text>
                  </View>
                  <View class="gap-1">
                    <Text class="text-xs font-semibold text-muted-foreground">References</Text>
                    <Button
                      class="min-h-8 items-start justify-center rounded-md px-2 py-1 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
                      onPress={() => specification(item())}
                    >
                      <Text class="text-sm text-foreground">Approved specification</Text>
                      <Text class="text-xs text-muted-foreground">
                        {"Revision " + item().specification_revision}
                      </Text>
                    </Button>
                    <Each of={item().references} key={(reference) => reference.id}>
                      {(read) => {
                        const title = () => {
                          const source = read().source;
                          return source.kind === "project"
                            ? projectName(source.project_id) + " / " + source.path
                            : source.name;
                        };
                        const revision = () => {
                          const version = read().version;
                          return version.kind === "git"
                            ? "Commit " + version.commit
                            : "Snapshot " + version.sha256;
                        };
                        return (
                          <Button
                            class="min-h-8 items-start justify-center rounded-md px-2 py-1 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
                            onPress={() =>
                              openDocument(
                                item().specification_revision + ":" + read().id,
                                title(),
                                revision(),
                                read().text,
                                /\.(md|markdown|mdx)$/i.test(title()),
                              )
                            }
                          >
                            <Text class="text-sm text-foreground">{title()}</Text>
                            <Text class="text-xs text-muted-foreground">
                              {purpose[read().purpose] + " · " + revision().slice(0, 18)}
                            </Text>
                          </Button>
                        );
                      }}
                    </Each>
                  </View>
                </View>
              }
            >
              <Button
                accessibilityLabel="Leader handoff"
                expanded={expanded()}
                class="w-full items-stretch gap-1 px-3 py-2.5 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
                onPress={() => expanded.update((value) => !value)}
              >
                <View class="flex-row items-center gap-2">
                  <Text class="flex-1 text-sm font-semibold text-foreground">Leader handoff</Text>
                  <Text class="text-xs text-muted-foreground">
                    {item().references.length +
                      1 +
                      (item().references.length ? " references" : " reference")}
                  </Text>
                  <DisclosureChevron expanded={expanded()} />
                </View>
                <Text class="text-sm text-foreground">{item().objective}</Text>
              </Button>
            </Collapsible>
          </View>
        )}
      </If>
    </View>
  );
}
