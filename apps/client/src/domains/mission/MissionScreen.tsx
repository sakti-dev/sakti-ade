import { cleanup, effect, Scroll, signal, Text, untracked, View, type JSX } from "nsh";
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

type Props = {
  missionId: string;
  mountHeader?: (render: () => JSX.Element) => () => void;
  onMissing?(id: string): void;
};
function MissionContent(props: Props) {
  const { value, notice, busy, uncertain, retry } = useMissionBrief(props);
  const lifecycle = useMissionLifecycle(props.missionId, () => props.onMissing?.(props.missionId));
  const inProgress = () => {
    const phase = lifecycle.state()?.phase;
    return phase === "build" || phase === "verify";
  };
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
  const renderWorkSlices = () => (
    <WorkSliceGraph
      slices={work.graph()?.slices ?? []}
      state={work.graph()?.graph_state}
      notice={work.notice()}
      projectName={projectName}
      openSlice={openSlice}
    />
  );
  const approved = signal(false);
  const reviewing = signal(false);
  const reviewBuild = () => {
    workers.selected.set(missionTab);
    reviewing.set(true);
    void lifecycle.refresh();
  };
  const showBuildReview = () => reviewing() && !buildId();
  const phase = () => {
    const snapshot = lifecycle.state();
    if (snapshot) return "Mission · " + phaseLabel[snapshot.phase];
    return snapshot === null ? "Mission · Specify" : "Mission";
  };

  const renderHeader = () => (
    <View
      testID="mission-header"
      class={
        "min-h-10 min-w-0 flex-row items-center gap-2 pr-2 " +
        (props.mountHeader ? "flex-1" : "border-b border-border pl-2")
      }
    >
      <View class="min-w-0 flex-1 flex-row items-center gap-2">
        <If when={value()?.brief.title}>
          {(title) => (
            <Text
              testID="mission-header-title"
              class="min-w-0 shrink truncate text-sm font-semibold text-foreground"
            >
              {title()}
            </Text>
          )}
        </If>
        <Text class="shrink-0 rounded-md bg-card px-2 py-1 text-xs text-muted-foreground">
          {phase()}
        </Text>
      </View>
      <If when={buildId()}>
        {(id) => (
          <BuildPanel
            missionId={props.missionId}
            buildId={id()}
            compact
            projectName={projectName}
            readOnly={lifecycle.unavailable() || lifecycle.state()?.phase !== "build"}
          />
        )}
      </If>
      <If when={showBuildReview()}>
        <ActionButton
          variant="secondary"
          label="Close Build review"
          onPress={() => reviewing.set(false)}
        />
      </If>
    </View>
  );
  if (props.mountHeader) cleanup(props.mountHeader(renderHeader));
  return (
    <View class="min-h-0 flex-1 bg-background">
      {!props.mountHeader && renderHeader()}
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
        <View class={!missionOpen() || showBuildReview() ? "hidden" : "min-h-0 flex-1"}>
          <SpecifyPanel
            missionId={props.missionId}
            readOnly={!!lifecycle.state() || lifecycle.unavailable()}
            phaseUnavailable={lifecycle.unavailable()}
            onPhaseConflict={() => void lifecycle.refresh()}
            showLeaderComposer={inProgress()}
            onBuildReviewAvailable={approved.set}
            onReviewBuild={
              lifecycle.state() === null && !lifecycle.unavailable() ? reviewBuild : undefined
            }
            mission={value()}
            canLoadConversation={lifecycle.state() !== undefined}
            retryLeader={lifecycle.state() ? undefined : () => void retry()}
            retryBusy={busy()}
            retryUncertain={!!uncertain()}
            workSlices={buildId() ? renderWorkSlices : undefined}
          />
        </View>
      </If>
      <If when={reviewing() && !buildId()}>
        <View class={showBuildReview() ? "min-h-0 flex-1" : "hidden"}>
          <Scroll class="flex-1">
            <View class="gap-3 p-4">
              <BuildPanel
                missionId={props.missionId}
                readOnly={lifecycle.unavailable() || !approved()}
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
        <MissionContent
          missionId={id()}
          mountHeader={props.mountHeader}
          onMissing={props.onMissing}
        />
      )}
    </Each>
  );
}
