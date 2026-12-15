import { cleanup, Scroll, signal, Text, View, type JSX } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import { getMission, retryLeader, sameMission, ServiceError } from "./api";
import { Review, selectionLabel } from "./review";
import type { Mission } from "./wire";

type Props = { missionId: string; onBack(): void; onMissing?(id: string): void };
function retryable(m: Mission) {
  return m.leader_attempt.status === "failed" || m.leader_attempt.status === "interrupted";
}
function Specify(props: Props) {
  const id = props.missionId,
    value = signal<Mission | null>(null),
    notice = signal("Loading Mission…"),
    busy = signal(false);
  const uncertain = signal<{ m: Mission; request: string } | null>(null),
    scope = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined,
    delay = 750;
  const stopTimer = () => {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
  };
  cleanup(() => {
    stopTimer();
    scope.abort();
  });
  function schedule() {
    stopTimer();
    const s = value()?.leader_attempt.status;
    if (!scope.signal.aborted && !uncertain() && (s === "queued" || s === "running"))
      timer = setTimeout(() => void load(), delay);
  }
  async function load() {
    if (scope.signal.aborted || busy()) return;
    stopTimer();
    busy.set(true);
    try {
      const next = await getMission(id, scope.signal);
      if (scope.signal.aborted) return;
      const old = value();
      if (old && !sameMission(old, next)) throw new Error();
      value.set(next);
      delay = 750;
      if (
        uncertain() &&
        next.leader_attempt.attempt_id !== uncertain()!.m.leader_attempt.attempt_id
      )
        uncertain.set(null);
      notice.set(uncertain() ? "Retry not confirmed. Resend the same retry request." : "");
    } catch (e) {
      if (scope.signal.aborted) return;
      if (e instanceof ServiceError && e.code === "mission_not_found" && props.onMissing) {
        props.onMissing(id);
        return;
      }
      notice.set(
        e instanceof ServiceError
          ? "Cannot load Mission: " + e.code
          : "Invalid or unavailable Mission response. Reload to try again.",
      );
      delay = Math.min(8000, delay * 2);
    } finally {
      if (!scope.signal.aborted) {
        busy.set(false);
        schedule();
      }
    }
  }
  async function retry() {
    const m = value();
    if (scope.signal.aborted || busy() || !m || !retryable(m)) return;
    stopTimer();
    busy.set(true);
    const op = uncertain() ?? { m, request: crypto.randomUUID() };
    try {
      const next = await retryLeader(op.m, op.request, scope.signal);
      if (scope.signal.aborted) return;
      value.set(next);
      uncertain.set(null);
      notice.set("Retry recorded.");
    } catch (e) {
      if (scope.signal.aborted) return;
      if (e instanceof ServiceError) {
        uncertain.set(null);
        notice.set("Retry rejected: " + e.code + ". Reload the current attempt.");
      } else {
        uncertain.set(op);
        notice.set("Retry not confirmed. Reload the Mission or resend the same retry request.");
      }
    } finally {
      if (!scope.signal.aborted) {
        busy.set(false);
        schedule();
      }
    }
  }
  void load();
  return (
    <View class="flex-1 bg-background">
      <View class="flex-row flex-wrap items-center gap-2 border-b border-border px-4 py-2">
        <ActionButton label="Back to Plan" onPress={props.onBack} />
        <Text class="text-base font-semibold text-foreground">Mission · Specify</Text>
      </View>
      <Scroll class="flex-1">
        <View class="gap-3 p-4">
          <If when={value()}>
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
                <If when={retryable(m())}>
                  <ActionButton
                    label={uncertain() ? "Resend same retry" : "Retry Leader turn"}
                    disabled={busy()}
                    onPress={() => void retry()}
                  />
                </If>
              </View>
            )}
          </If>
          <If when={!!notice()}>
            <Text class="text-sm text-muted-foreground">{notice()}</Text>
          </If>
          <ActionButton label="Reload Mission" disabled={busy()} onPress={() => void load()} />
        </View>
      </Scroll>
    </View>
  );
}
export function MissionScreen(props: Props): JSX.Element {
  return (
    <Each of={[props.missionId]} key={(id) => id}>
      {(id) => <Specify missionId={id()} onBack={props.onBack} onMissing={props.onMissing} />}
    </Each>
  );
}
