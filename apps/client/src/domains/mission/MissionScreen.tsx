import { effect, Scroll, signal, Text, untracked, View, type JSX } from "nsh";
import { Button } from "nsh/base";
import { ActionButton } from "~/shared/ui/plan-controls";
import { BuildPanel } from "./build/BuildPanel";
import { SpecifyPanel } from "./specify/SpecifyPanel";
import { WorkSliceGraph } from "./work-slices/WorkSliceGraph";
import { useWorkSlices, type WorkSlice } from "./work-slices/work-slices";
import { WorkspaceTabs } from "~/domains/workspace/WorkspaceTabs";
import { WorkerAttemptPicker } from "~/domains/workers/chat/WorkerAttemptPicker";
import { WorkerChatPanel } from "~/domains/workers/chat/WorkerChatPanel";
import { missionTab, useWorkerTabs } from "~/domains/workers/chat/useWorkerTabs";
import { phaseLabel, useMissionLifecycle } from "./useMissionLifecycle";
import { useMissionBrief } from "./useMissionBrief";

type Props = { missionId: string; onBack(): void; onMissing?(id: string): void };
function MissionContent(props: Props) {
  const { value, notice, busy, uncertain, load, retry } = useMissionBrief(props);
  const lifecycle = useMissionLifecycle(props.missionId, () => props.onMissing?.(props.missionId));
  const buildId = () => lifecycle.state()?.build.build_id;
  const work = useWorkSlices(props.missionId, buildId);
  const workers = useWorkerTabs();
  effect(() => {
    const slices = work.graph()?.slices;
    if (slices) untracked(() => workers.bindWaiting(slices));
  });
  const missionOpen = () => workers.selected() === missionTab;
  const liveSlice = (id: string) => work.graph()?.slices.find((slice) => slice.id === id);
  const projectName = (id: string) =>
    value()?.projects.find((project) => project.project_id === id)?.name ?? "Project";
  const openSlice = (slice: WorkSlice) => workers.open(slice, slice.attempt?.attempt_id ?? null);
  const approved = signal(false);
  const reloadVersion = signal(0);
  const selection = signal<"specify" | "worktrees" | null>(null);
  const openedWorktrees = signal(false);
  const showWorktrees = () =>
    selection() === "worktrees" || (selection() === null && !!lifecycle.state());
  const openWorktrees = () => {
    workers.selected.set(missionTab);
    openedWorktrees.set(true);
    selection.set("worktrees");
    void lifecycle.refresh();
  };
  const phase = () => {
    const snapshot = lifecycle.state();
    if (snapshot) return "Mission · " + phaseLabel[snapshot.phase];
    return snapshot === null ? "Mission · Specify" : "Mission";
  };

  const headerButton =
    "size-8 items-center justify-center rounded-md hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50 motion-safe:transition-colors motion-safe:duration-150";

  return (
    <View class="min-h-0 flex-1 bg-background">
      <View class="min-h-10 flex-row flex-wrap items-center gap-2 border-b border-border px-2">
        <Button accessibilityLabel="Back to Plan" class={headerButton} onPress={props.onBack}>
          <Text accessible={false} class="text-base text-muted-foreground">
            ←
          </Text>
        </Button>
        <View class="min-w-0 flex-1 flex-row flex-wrap items-center gap-2">
          <If when={value()?.brief.title}>
            {(title) => <Text class="text-sm font-semibold text-foreground">{title()}</Text>}
          </If>
          <Text class="rounded-md bg-card px-2 py-1 text-xs text-muted-foreground">{phase()}</Text>
        </View>
        <If
          when={showWorktrees()}
          else={
            <If when={!!lifecycle.state()}>
              <ActionButton variant="secondary" label="View worktrees" onPress={openWorktrees} />
            </If>
          }
        >
          <ActionButton
            variant="secondary"
            label="View specification"
            onPress={() => {
              workers.selected.set(missionTab);
              selection.set("specify");
            }}
          />
        </If>
        <Button
          accessibilityLabel="Reload Mission"
          class={headerButton}
          disabled={busy()}
          onPress={() => {
            reloadVersion.update((version) => version + 1);
            void load();
            void lifecycle.refresh();
          }}
        >
          <Text accessible={false} class="text-base text-muted-foreground">
            ↻
          </Text>
        </Button>
      </View>
      <If when={workers.tabs().length > 0}>
        <WorkspaceTabs
          label="Mission tabs"
          items={[
            { id: missionTab, label: "Mission", description: "Mission", closable: false },
            ...workers.tabs().map((tab) => ({
              id: tab.id,
              label: tab.slice.title,
              description:
                "Worker: " +
                tab.slice.title +
                (tab.attempt && liveSlice(tab.slice.id)?.attempt?.attempt_id !== tab.attempt
                  ? " · previous attempt"
                  : ""),
            })),
          ]}
          selected={workers.selected()}
          onSelect={workers.selected.set}
          onClose={workers.close}
          onEmpty={() => workers.selected.set(missionTab)}
        />
      </If>
      <If when={lifecycle.unavailable()}>
        <Text class="px-4 py-2 text-sm text-muted-foreground">
          Could not refresh the Mission phase.
        </Text>
      </If>
      <If when={notice()}>
        {(message) => <Text class="px-4 py-2 text-sm text-muted-foreground">{message()}</Text>}
      </If>
      <If when={lifecycle.state() === undefined && !lifecycle.unavailable()}>
        <Text class="px-4 py-2 text-sm text-muted-foreground">Loading Mission phase…</Text>
      </If>
      <If when={lifecycle.state() !== undefined || !!value()}>
        <View class={!missionOpen() || showWorktrees() ? "hidden" : "min-h-0 flex-1"}>
          <SpecifyPanel
            missionId={props.missionId}
            readOnly={!!lifecycle.state() || lifecycle.unavailable()}
            onBuildReviewAvailable={approved.set}
            onReviewBuild={
              lifecycle.state() === null && !lifecycle.unavailable() ? openWorktrees : undefined
            }
            mission={value()}
            reloadVersion={reloadVersion()}
            canLoadConversation={lifecycle.state() !== undefined}
            retryLeader={lifecycle.state() ? undefined : () => void retry()}
            retryBusy={busy()}
            retryUncertain={!!uncertain()}
          />
        </View>
      </If>
      <If when={openedWorktrees() || !!lifecycle.state()}>
        <View class={missionOpen() && showWorktrees() ? "min-h-0 flex-1" : "hidden"}>
          <Scroll class="flex-1">
            <View class="gap-3 p-4">
              <If when={buildId()}>
                <WorkSliceGraph
                  slices={work.graph()?.slices ?? []}
                  state={work.graph()?.graph_state}
                  notice={work.notice()}
                  projectName={projectName}
                  openSlice={openSlice}
                />
              </If>
              <BuildPanel
                missionId={props.missionId}
                buildId={lifecycle.state()?.build.build_id}
                readOnly={
                  lifecycle.unavailable() ||
                  (lifecycle.state() ? lifecycle.state()?.phase !== "build" : !approved())
                }
                onBuildRecorded={() => void lifecycle.refresh()}
              />
            </View>
          </Scroll>
        </View>
      </If>
      <If when={buildId()}>
        {(build) => (
          <Each of={workers.tabs()} key={(tab) => tab.id}>
            {(tab) => {
              const active = () => workers.selected() === tab().id;
              const currentAttempt = () => liveSlice(tab().slice.id)?.attempt?.attempt_id;
              const attempt = () => tab().attempt;
              const scope = () => ({
                mission: props.missionId,
                build: build(),
                slice: tab().slice.id,
              });
              return (
                <View class={active() ? "min-h-0 flex-1" : "hidden"}>
                  <WorkerAttemptPicker
                    target={scope()}
                    selected={attempt() ?? null}
                    onOpen={(attemptId) =>
                      workers.open(liveSlice(tab().slice.id) ?? tab().slice, attemptId)
                    }
                  />
                  <If
                    when={attempt()}
                    else={
                      <Text class="px-4 py-3 text-sm text-muted-foreground">
                        Waiting for this Worker to start…
                      </Text>
                    }
                  >
                    {(attemptId) => (
                      <Each of={[attemptId()]} key={(id) => id}>
                        {(id) => (
                          <WorkerChatPanel
                            target={{ ...scope(), attempt: id() }}
                            title={tab().slice.title}
                            project={projectName(tab().slice.project_id)}
                            visible={active()}
                            current={currentAttempt() === id()}
                          />
                        )}
                      </Each>
                    )}
                  </If>
                </View>
              );
            }}
          </Each>
        )}
      </If>
    </View>
  );
}
export function MissionScreen(props: Props): JSX.Element {
  return (
    <Each of={[props.missionId]} key={(id) => id}>
      {(id) => (
        <MissionContent missionId={id()} onBack={props.onBack} onMissing={props.onMissing} />
      )}
    </Each>
  );
}
