import { signal } from "nsh";
import type { WorkSlice } from "~/domains/mission/work-slices/work-slices";

export type WorkerTab = {
  id: string;
  slice: WorkSlice;
  attempt: string | null;
};

export const missionTab = "mission";

export function useWorkerTabs() {
  const tabs = signal<WorkerTab[]>([]);
  const selected = signal(missionTab);
  function open(slice: WorkSlice, attempt: string | null) {
    const existing = tabs().find((tab) => tab.slice.id === slice.id && tab.attempt === attempt);
    if (existing) {
      selected.set(existing.id);
      return;
    }
    const id = slice.id + ":" + (attempt ?? "waiting");
    if (!tabs().some((tab) => tab.id === id)) {
      tabs.set([
        ...tabs().filter((tab) => !(attempt && tab.slice.id === slice.id && tab.attempt === null)),
        { id, slice, attempt },
      ]);
    }
    selected.set(id);
  }
  function bindWaiting(slices: readonly WorkSlice[]) {
    const prior = tabs();
    const next = prior.map((tab) => {
      if (tab.attempt) return tab;
      const slice = slices.find((entry) => entry.id === tab.slice.id);
      return slice?.attempt ? { ...tab, attempt: slice.attempt.attempt_id } : tab;
    });
    if (next.some((tab, index) => tab !== prior[index])) tabs.set(next);
  }
  function close(id: string) {
    const prior = tabs();
    const index = prior.findIndex((tab) => tab.id === id);
    if (index === -1) return;
    const next = prior.filter((tab) => tab.id !== id);
    tabs.set(next);
    if (selected() === id) selected.set(next[index - 1]?.id ?? next[index]?.id ?? missionTab);
  }
  return { tabs, selected, open, close, bindWaiting };
}
