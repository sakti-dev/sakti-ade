import { Scroll, signal, Text, View, type JSX } from "nsh";
import { Button } from "nsh/base";
import { ActionButton } from "~/shared/ui/plan-controls";
import { BuildPanel } from "./build/BuildPanel";
import { SpecifyPanel } from "./specify/SpecifyPanel";
import { phaseLabel, useMissionLifecycle } from "./useMissionLifecycle";
import { useMissionBrief } from "./useMissionBrief";

type Props = { missionId: string; onBack(): void; onMissing?(id: string): void };
function MissionContent(props: Props) {
  const { value, notice, busy, uncertain, load, retry } = useMissionBrief(props);
  const lifecycle = useMissionLifecycle(props.missionId, () => props.onMissing?.(props.missionId));
  const approved = signal(false);
  const reloadVersion = signal(0);
  const selection = signal<"specify" | "worktrees" | null>(null);
  const openedWorktrees = signal(false);
  const showWorktrees = () =>
    selection() === "worktrees" || (selection() === null && !!lifecycle.state());
  const openWorktrees = () => {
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
            <If
              when={
                !!lifecycle.state() ||
                (lifecycle.state() === null && approved() && !lifecycle.unavailable())
              }
            >
              <ActionButton
                variant="secondary"
                label={lifecycle.state() ? "View worktrees" : "Review Build"}
                onPress={openWorktrees}
              />
            </If>
          }
        >
          <ActionButton
            variant="secondary"
            label="View specification"
            onPress={() => selection.set("specify")}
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
        <View class={showWorktrees() ? "hidden" : "min-h-0 flex-1"}>
          <SpecifyPanel
            missionId={props.missionId}
            readOnly={!!lifecycle.state() || lifecycle.unavailable()}
            onBuildReviewAvailable={approved.set}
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
        <View class={showWorktrees() ? "min-h-0 flex-1" : "hidden"}>
          <Scroll class="flex-1">
            <View class="gap-3 p-4">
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
