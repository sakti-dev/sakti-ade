import { ChatContextMode } from "~/domains/context/chat-context-mode";
import { cleanup, effect, Scroll, signal, Text, untracked, View, type JSX } from "nsh";
import type { ExploreRun } from "~/contracts/chat";
import { ExploreTranscript, type ChatDocument } from "~/domains/chat/components/ExploreRunTabs";
import { FileWorkspace, repositoryTabs } from "~/domains/repository/FileWorkspace";
import {
  type useRepositoryFiles,
  useSelectOpenedRepositoryTab,
} from "~/domains/repository/useRepositoryFiles";
import { ActionButton } from "~/shared/ui/plan-controls";
import { BuildPanel } from "./build/BuildPanel";
import { SpecifyPanel } from "./specify/SpecifyPanel";
import { WorkSliceGraph } from "./work-slices/WorkSliceGraph";
import { useWorkSlices, type WorkSlice } from "./work-slices/work-slices";
import { WorkspaceTabs } from "~/domains/workspace/WorkspaceTabs";
import { WorkerChatPanel } from "~/domains/workers/chat/WorkerChatPanel";
import { missionTab, useWorkerTabs } from "~/domains/workers/chat/useWorkerTabs";
import { phaseLabel, useMissionLifecycle } from "./useMissionLifecycle";
import { useMissionBrief } from "./useMissionBrief";
import { OnboardingConversation } from "./onboarding/OnboardingConversation";
import { MissionReview } from "./review/MissionReview";
import { useMissionPermission } from "./useMissionPermission";

type Props = {
  missionId: string;
  files?: ReturnType<typeof useRepositoryFiles>;
  mountHeader?: (render: () => JSX.Element) => () => void;
  onMissing?(id: string): void;
  onBoardChanged?(): void;
};
const specificationTab = "specification";

function MissionContent(props: Props & { brief: ReturnType<typeof useMissionBrief> }) {
  const { value, notice, busy, uncertain, retry } = props.brief;
  const lifecycle = useMissionLifecycle(props.missionId, () => props.onMissing?.(props.missionId));
  const buildId = () => lifecycle.state()?.build.build_id;
  const work = useWorkSlices(props.missionId, buildId);
  const selected = signal(missionTab);

  const workers = useWorkerTabs(selected);
  const permission = useMissionPermission(
    props.missionId,
    () => value()?.permission_mode,
    () =>
      workers.tabs().some((tab) => tab.id === selected())
        ? "full_access"
        : value()?.phase === "specify"
          ? "accept_edits"
          : "ask_for_approval",
  );
  const specificationOpen = signal(false);
  const documents = signal<ChatDocument[]>([]);
  const explorations = signal<{ id: string; run: () => ExploreRun }[]>([]);
  const files = props.files;
  useSelectOpenedRepositoryTab(files, selected.set);
  const fileTabs = () => (files ? repositoryTabs(files) : []);
  const repositorySelected = () => files?.tabs().some((tab) => tab.id === selected());
  function openSpecification() {
    specificationOpen.set(true);
    selected.set(specificationTab);
  }
  function openDocument(document: ChatDocument) {
    if (!documents().some(({ id }) => id === document.id))
      documents.update((tabs) => [...tabs, document]);
    selected.set(document.id);
  }
  function openExplore(run: () => ExploreRun) {
    const id = "explore:" + run().id;
    if (!explorations().some((item) => item.id === id)) {
      explorations.update((items) => [...items, { id, run }]);
    }
    selected.set(id);
  }
  function selectTab(id: string) {
    if (files?.tabs().some((tab) => tab.id === id)) files.selectTab(id);
    selected.set(id);
  }
  function closeTab(id: string) {
    if (id === missionTab) return;
    if (id === specificationTab) {
      specificationOpen.set(false);
    } else if (documents().some((document) => document.id === id)) {
      documents.update((tabs) => tabs.filter((document) => document.id !== id));
    } else if (id.startsWith("explore:")) {
      explorations.update((items) => items.filter((item) => item.id !== id));
    } else if (files?.tabs().some((tab) => tab.id === id)) {
      files.closeTab(id);
    } else {
      workers.close(id);
      return;
    }
    if (selected() === id) selected.set(missionTab);
  }
  effect(() => {
    const slices = work.graph()?.slices;
    if (slices) untracked(() => workers.bindWaiting(slices));
  });
  const missionOpen = () => selected() === missionTab;
  const liveSlice = (id: string) => work.graph()?.slices.find((slice) => slice.id === id);
  const projectName = (id: string) =>
    value()?.projects.find((project) => project.project_id === id)?.name ?? "Project";
  const openSlice = (slice: WorkSlice) => workers.open(slice, slice.attempt?.attempt_id ?? null);
  const renderBuildActivity = (
    ask: (build: string, text: string) => void,
    canAsk: () => boolean,
  ) => (
    <>
      <If when={buildId()}>
        {(id) => (
          <BuildPanel
            missionId={props.missionId}
            buildId={id()}
            compact
            projectName={projectName}
            readOnly={lifecycle.unavailable() || lifecycle.state()?.phase !== "build"}
            onAskLeader={ask}
            canAskLeader={canAsk}
          />
        )}
      </If>
      <WorkSliceGraph
        slices={work.graph()?.slices ?? []}
        state={work.graph()?.graph_state}
        notice={work.notice()}
        projectName={projectName}
        openSlice={openSlice}
      />
    </>
  );
  const approved = signal(false);
  const reviewing = signal(false);
  const reviewBuild = () => {
    selected.set(missionTab);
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
      <If when={showBuildReview()}>
        <ActionButton
          variant="secondary"
          label="Close Build review"
          onPress={() => reviewing.set(false)}
        />
      </If>
    </View>
  );
  const mountHeader = props.mountHeader;
  if (mountHeader) {
    let mounted = true;
    let removeHeader: (() => void) | undefined;
    queueMicrotask(() => {
      if (mounted) removeHeader = mountHeader(renderHeader);
    });
    cleanup(() => {
      mounted = false;
      removeHeader?.();
    });
  }
  return (
    <View class="min-h-0 flex-1 bg-background">
      {!props.mountHeader && renderHeader()}
      <If
        when={
          specificationOpen() ||
          documents().length ||
          explorations().length ||
          workers.tabs().length ||
          fileTabs().length
        }
      >
        <WorkspaceTabs
          label="Mission tabs"
          items={[
            { id: missionTab, label: "Chat", description: "Chat", closable: false },
            ...(specificationOpen()
              ? [{ id: specificationTab, label: "Specification", description: "Specification" }]
              : []),
            ...documents().map(({ id, title, description }) => ({
              id,
              label: title,
              description: description ?? title,
            })),
            ...fileTabs(),
            ...explorations().map(({ id, run }) => ({
              id,
              label: "Explore · " + run().title,
              description: "Explore: " + run().title,
            })),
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
          selected={selected()}
          onSelect={selectTab}
          onClose={closeTab}
          onEmpty={() => selected.set(missionTab)}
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
        <View
          class={
            selected() === specificationTab || (missionOpen() && !showBuildReview())
              ? "min-h-0 flex-1"
              : "hidden"
          }
        >
          <SpecifyPanel
            missionId={props.missionId}

            readOnly={!!lifecycle.state() || lifecycle.unavailable()}
            phaseUnavailable={lifecycle.unavailable()}
            onPhaseConflict={() => void lifecycle.refresh()}
            showLeaderComposer={!!lifecycle.state()}
            onBuildReviewAvailable={approved.set}
            onReviewBuild={
              lifecycle.state() === null && !lifecycle.unavailable() ? reviewBuild : undefined
            }
            mission={value()}
            permission={{
              mode: permission.mode(),
              pendingMode: permission.pendingMode(),
              issue: permission.issue(),
              onChange: permission.change,
            }}
            canLoadConversation={lifecycle.state() !== undefined}
            retryLeader={lifecycle.state() ? undefined : () => void retry()}
            retryBusy={busy()}
            retryUncertain={!!uncertain()}
            buildActivity={buildId() ? renderBuildActivity : undefined}
            reviewActivity={
              <If when={lifecycle.state()?.phase === "in_review"}>
                <MissionReview
                  missionId={props.missionId}
                  onChanged={() => void lifecycle.refresh()}
                  onOpenDocument={openDocument}
                />
              </If>
            }
            showSpecification={selected() === specificationTab}
            onOpenSpecification={openSpecification}
            onOpenDocument={openDocument}
            onOpenExplore={openExplore}
          />
        </View>
      </If>
      <If when={reviewing() && !buildId()}>
        <View class={missionOpen() && showBuildReview() ? "min-h-0 flex-1" : "hidden"}>
          <Scroll class="flex-1">
            <View class="gap-3 p-4">
              <BuildPanel
                missionId={props.missionId}
                readOnly={lifecycle.unavailable() || !approved()}
                onBuildRecorded={() => void lifecycle.refresh()}
                onOpenDocument={openDocument}
              />
            </View>
          </Scroll>
        </View>
      </If>
      {files && (
        <View class={repositorySelected() ? "min-h-0 min-w-0 flex-1" : "hidden"}>
          <FileWorkspace files={files} embedded />
        </View>
      )}
      <Each of={explorations()} key={(item) => item.id}>
        {(item) => (
          <View class={selected() === item().id ? "min-h-0 flex-1" : "hidden"}>
            <ExploreTranscript run={item().run()} assignedBy="Leader" />
          </View>
        )}
      </Each>
      <Each of={documents()} key={(document) => document.id}>
        {(document) => (
          <View class={selected() === document().id ? "min-h-0 flex-1" : "hidden"}>
            {document().render()}
          </View>
        )}
      </Each>
      <If when={buildId()}>
        {(build) => (
          <Each of={workers.tabs()} key={(tab) => tab.id}>
            {(tab) => {
              const active = () => selected() === tab().id;
              const currentAttempt = () => liveSlice(tab().slice.id)?.attempt?.attempt_id;
              const attempt = () => tab().attempt;
              const scope = () => ({
                mission: props.missionId,
                build: build(),
                slice: tab().slice.id,
              });
              return (
                <View class={active() ? "min-h-0 flex-1" : "hidden"}>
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
                            projects={value()?.projects ?? []}
                            permission={{
                              mode: permission.mode(),
                              pendingMode: permission.pendingMode(),
                              issue: permission.issue(),
                              onChange: permission.change,
                            }}
                            onOpenDocument={openDocument}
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
      {(id) => {
        const contextOpen = signal(false);
        const brief = useMissionBrief({ missionId: id(), onMissing: props.onMissing });
        const onboardingHeader = () => (
          <View testID="mission-header" class="min-h-10 min-w-0 flex-row items-center gap-2 pr-2">
            <Text
              testID="mission-header-title"
              class="min-w-0 shrink truncate text-sm font-semibold text-foreground"
            >
              {brief.onboarding()?.title}
            </Text>
            <Text class="shrink-0 rounded-md bg-card px-2 py-1 text-xs text-muted-foreground">
              {brief.onboarding()?.phase === "done" ? "Mission · Done" : "Mission · Onboarding"}
            </Text>
          </View>
        );
        return (
          <ChatContextMode.Provider value={contextOpen}>
            <If when={!!brief.onboarding()}>
              {() => {
                let mounted = true;
                let removeHeader: (() => void) | undefined;
                queueMicrotask(() => {
                  if (mounted) removeHeader = props.mountHeader?.(onboardingHeader);
                });
                cleanup(() => {
                  mounted = false;
                  removeHeader?.();
                });
                return (
                  <>
                    <If when={!props.mountHeader}>{onboardingHeader()}</If>
                    <OnboardingConversation
                      missionId={id()}
                      files={props.files}
                      onChanged={() => {
                        void brief.refresh();
                        props.onBoardChanged?.();
                      }}
                    />
                  </>
                );
              }}
            </If>
            <If when={brief.value()}>
              <MissionContent
                brief={brief}
                missionId={id()}
                files={props.files}
                mountHeader={props.mountHeader}
                onMissing={props.onMissing}
              />
            </If>
            <If when={!brief.value() && !brief.onboarding()}>
              <Text class="p-4 text-sm text-muted-foreground">{brief.notice()}</Text>
            </If>
          </ChatContextMode.Provider>
        );
      }}
    </Each>
  );
}
