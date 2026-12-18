import { cleanup, signal } from "nsh";
import {
  getMissionDetail,
  retryLeader,
  sameMission,
  ServiceError,
  type OnboardingMission,
} from "./api";
import type { Mission } from "./wire";

function retryable(m: Mission) {
  return m.leader_attempt.status === "failed" || m.leader_attempt.status === "interrupted";
}
function pollDelay(m: Mission) {
  const status = m.leader_attempt.status;
  return status === "queued" || status === "running" ? 750 : 5000;
}
export function useMissionBrief(props: { missionId: string; onMissing?(id: string): void }) {
  const id = props.missionId,
    value = signal<Mission | null>(null),
    onboarding = signal<OnboardingMission | null>(null),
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
    if (!scope.signal.aborted) timer = setTimeout(() => void load(), delay);
  }
  async function load() {
    if (scope.signal.aborted || busy()) return;
    stopTimer();
    busy.set(true);
    try {
      const next = await getMissionDetail(id, scope.signal);
      if (scope.signal.aborted) return;
      if ("workflow" in next) {
        onboarding.set(next);
        delay = 5000;
        notice.set("");
        return;
      }
      const old = value();
      if (old && !sameMission(old, next)) throw new Error();
      value.set(next);
      delay = pollDelay(next);
      if (
        uncertain() &&
        next.leader_attempt.attempt_id !== uncertain()!.m.leader_attempt.attempt_id
      )
        uncertain.set(null);
      notice.set(uncertain() ? "Retry not confirmed. Resend the same retry request." : "");
    } catch (e) {
      if (scope.signal.aborted) return;
      if (e instanceof ServiceError && e.code === "mission_not_found" && props.onMissing) {
        scope.abort();
        props.onMissing(id);
        return;
      }
      notice.set(
        e instanceof ServiceError
          ? "Cannot load Mission: " + e.code
          : "Could not sync the Mission. Retrying…",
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
      delay = pollDelay(next);
      uncertain.set(null);
      notice.set("Retry recorded.");
    } catch (e) {
      if (scope.signal.aborted) return;
      if (e instanceof ServiceError) {
        uncertain.set(null);
        delay = 750;
        notice.set("Retry rejected: " + e.code + ". Checking the current attempt…");
      } else {
        uncertain.set(op);
        delay = 750;
        notice.set("Retry not confirmed. Resend the same retry request.");
      }
    } finally {
      if (!scope.signal.aborted) {
        busy.set(false);
        schedule();
      }
    }
  }
  void load();
  return { value, onboarding, notice, busy, uncertain, retry, refresh: load };
}
