import { Scroll, signal, Text, View, type JSX } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import { BuildPanel } from "./build/BuildPanel";
import { Review, selectionLabel } from "./review";
import { SpecifyPanel } from "./specify/SpecifyPanel";
import { phaseLabel, useMissionLifecycle } from "./useMissionLifecycle";
import { useMissionBrief } from "./useMissionBrief";

type Props = { missionId: string; onBack(): void; onMissing?(id: string): void };
function MissionContent(props: Props) {
  const { value, notice, busy, uncertain, load, retry } = useMissionBrief(props);
  const lifecycle = useMissionLifecycle(props.missionId, () => props.onMissing?.(props.missionId));
  const approved = signal(false);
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

  return (
    <View class="flex-1 bg-background">
      <View class="flex-row flex-wrap items-center gap-2 border-b border-border px-4 py-2">
        <ActionButton label="Back to Plan" onPress={props.onBack} />
        <Text class="text-base font-semibold text-foreground">{phase()}</Text>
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
                label={lifecycle.state() ? "View worktrees" : "Review Build"}
                onPress={openWorktrees}
              />
            </If>
          }
        >
          <ActionButton label="View specification" onPress={() => selection.set("specify")} />
        </If>
        <ActionButton
          label="Reload Mission"
          disabled={busy()}
          onPress={() => {
            void load();
            void lifecycle.refresh();
          }}
        />
      </View>
      <Scroll class="flex-1">
        <View class="gap-3 p-4">
          <If when={lifecycle.unavailable()}>
            <Text class="text-sm text-muted-foreground">Could not refresh the Mission phase.</Text>
          </If>
          <If when={lifecycle.state() === undefined && !lifecycle.unavailable()}>
            <Text class="text-sm text-muted-foreground">Loading Mission phase…</Text>
          </If>
          <If when={lifecycle.state() !== undefined}>
            <View class={showWorktrees() ? "hidden" : "gap-3"}>
              <SpecifyPanel
                missionId={props.missionId}
                readOnly={!!lifecycle.state() || lifecycle.unavailable()}
                onBuildReviewAvailable={approved.set}
              />
            </View>
          </If>
          <If when={openedWorktrees() || !!lifecycle.state()}>
            <View class={showWorktrees() ? "gap-3" : "hidden"}>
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
          </If>
          <If when={showWorktrees() || lifecycle.state() ? null : value()}>
            {(m) => (
              <View class="gap-3">
                <Review brief={m().brief} projects={m().projects} />
                <Text class="text-xs text-muted-foreground">
                  {"Mission: " + m().mission_id + " · revision " + m().proposal_revision}
                </Text>
                <Text class="text-xs text-muted-foreground">
                  {"Conversation: " + m().conversation_id}
                </Text>
                <Text class="text-sm font-medium text-foreground">
                  {"Leader: " + selectionLabel(m().leader_selection)}
                </Text>
                <Text class="text-sm text-foreground">
                  {"Leader turn: " + m().leader_attempt.status}
                </Text>
                <Text class="text-xs text-muted-foreground">
                  {"Attempt: " + m().leader_attempt.attempt_id}
                </Text>
                <If when={!!m().leader_attempt.assistant_text}>
                  <Text class="text-sm text-foreground">{m().leader_attempt.assistant_text}</Text>
                </If>
                <If when={!!m().leader_attempt.error_code}>
                  <Text class="text-sm text-destructive">
                    {"Leader could not finish: " + m().leader_attempt.error_code}
                  </Text>
                </If>
                <If
                  when={
                    m().leader_attempt.status === "failed" ||
                    m().leader_attempt.status === "interrupted"
                  }
                >
                  <ActionButton
                    label={uncertain() ? "Resend same retry" : "Retry Leader turn"}
                    disabled={busy()}
                    onPress={() => void retry()}
                  />
                </If>
              </View>
            )}
          </If>
          <If when={!lifecycle.state() && !!notice()}>
            <Text class="text-sm text-muted-foreground">{notice()}</Text>
          </If>
        </View>
      </Scroll>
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
