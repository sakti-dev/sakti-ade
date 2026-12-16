import { cleanup, signal } from "nsh";
import { hostOrigin } from "~/shared/host/host-connection";
import { record, u32, uuid } from "./wire";

export const phaseLabel = {
  build: "Build",
  verify: "Verify",
  in_review: "In Review",
  done: "Done",
} as const;

type Snapshot = {
  build: { mission_id: string; build_id: string; spec_revision: number };
  phase: keyof typeof phaseLabel;
  version: number;
};

function snapshot(value: unknown, id: string): Snapshot {
  if (
    !record(value) ||
    !record(value.build) ||
    value.build.mission_id !== id ||
    !uuid(value.build.build_id) ||
    !u32(value.build.spec_revision) ||
    value.build.spec_revision === 0 ||
    (value.phase !== "build" &&
      value.phase !== "verify" &&
      value.phase !== "in_review" &&
      value.phase !== "done") ||
    typeof value.version !== "number" ||
    !Number.isSafeInteger(value.version) ||
    value.version < 1
  )
    throw new Error("Invalid Mission lifecycle");
  return {
    build: {
      mission_id: id,
      build_id: value.build.build_id,
      spec_revision: value.build.spec_revision,
    },
    phase: value.phase,
    version: value.version,
  };
}

export function useMissionLifecycle(id: string, onMissing: () => void) {
  const state = signal<Snapshot | null | undefined>(undefined);
  const unavailable = signal(false);
  const owner = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let loading = false;
  cleanup(() => {
    clearTimeout(timer);
    owner.abort();
  });

  async function refresh() {
    if (loading || owner.signal.aborted) return;
    clearTimeout(timer);
    loading = true;
    try {
      const response = await fetch(hostOrigin + "/v1/missions/" + id + "/lifecycle", {
        cache: "no-store",
        redirect: "error",
        signal: AbortSignal.any([owner.signal, AbortSignal.timeout(5000)]),
      });
      const raw = await response.text();
      if (owner.signal.aborted) return;
      if (raw.length > 8192) throw new Error("Mission lifecycle response too large");
      const value: unknown = JSON.parse(raw);
      const prior = state();
      if (response.status === 404 && record(value)) {
        if (value.code === "mission_not_found") {
          owner.abort();
          onMissing();
          return;
        }
        if (value.code !== "build_not_found" || prior) {
          throw new Error("Invalid Mission lifecycle");
        }
        state.set(null);
      } else {
        if (response.status !== 200) throw new Error("Mission lifecycle unavailable");
        const next = snapshot(value, id);
        if (
          prior &&
          (prior.build.build_id !== next.build.build_id ||
            prior.build.spec_revision !== next.build.spec_revision ||
            next.version < prior.version ||
            (next.version === prior.version && next.phase !== prior.phase))
        )
          throw new Error("Mission lifecycle changed unexpectedly");
        state.set(next);
      }
      unavailable.set(false);
    } catch {
      if (!owner.signal.aborted) unavailable.set(true);
    } finally {
      loading = false;
      if (!owner.signal.aborted && (unavailable() || state()?.phase !== "done"))
        timer = setTimeout(() => void refresh(), 5000);
    }
  }

  void refresh();
  return { state, unavailable, refresh };
}
