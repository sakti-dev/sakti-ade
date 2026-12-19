import { cleanup, computed, effect, signal, untracked } from "nsh";
import { hostOrigin } from "~/shared/host/host-connection";
import { missionChanges } from "./changes";

export function useMissionGit(
  missionId: () => string,
  visible: () => boolean,
  selection?: () => { key: "attempt" | "review"; id: string } | undefined,
) {
  const key = computed(() => {
    const value = selection?.();
    return value ? "?" + value.key + "=" + encodeURIComponent(value.id) : "";
  });
  const mission = computed(() => ({ id: missionId(), query: key() }));
  const snapshot = signal<{
    mission: ReturnType<typeof mission>;
    value: ReturnType<typeof missionChanges>;
  } | null>(null);
  const error = signal<string | null>(null);
  const search = signal<{ mission: ReturnType<typeof mission>; text: string }>();
  const query = () => {
    const current = search();
    return current?.mission === mission() ? current.text : "";
  };
  const setQuery = (text: string) => search.set({ mission: mission(), text });
  let scope: AbortController | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  function stop() {
    scope?.abort();
    clearTimeout(timer);
  }

  effect(() => {
    const id = missionId();
    const query = key();
    const shown = visible();
    stop();
    if (!id || !shown || (selection && !query)) return;
    const controller = new AbortController();
    scope = controller;
    const requestMission = mission();
    async function load() {
      try {
        const response = await fetch(hostOrigin + "/v1/missions/" + id + "/git" + query, {
          cache: "no-store",
          redirect: "error",
          signal: AbortSignal.any([controller.signal, AbortSignal.timeout(12000)]),
        });
        if (!response.ok) throw new Error("Mission Git unavailable");
        const value = missionChanges(await response.json(), id);
        if (!controller.signal.aborted) {
          snapshot.set({ mission: requestMission, value });
          error.set(null);
        }
      } catch {
        if (!controller.signal.aborted) {
          if (selection) snapshot.set(null);
          error.set("Could not load the latest Mission changes.");
        }
      } finally {
        if (!controller.signal.aborted) timer = setTimeout(() => void load(), 6000);
      }
    }
    untracked(() => {
      error.set(null);
      void load();
    });
  });
  cleanup(stop);

  function current() {
    const result = snapshot();
    return result && result.mission === mission() ? result.value : null;
  }
  return { current, error, query, setQuery };
}
