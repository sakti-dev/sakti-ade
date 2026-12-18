import { cleanup, effect, signal } from "nsh";
import { loadMissionBoard } from "./board-api";
import type { InboxMission } from "./inbox-model";

const refreshMs = 15_000;

export function useMissionInbox(sampleMissions?: readonly InboxMission[], revision?: () => number) {
  const cards = signal<readonly InboxMission[]>(sampleMissions ?? []);
  const status = signal<"loading" | "online" | "offline">(sampleMissions ? "online" : "loading");
  const query = signal("");
  const lifetime = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let request = 0;

  async function refresh() {
    const started = ++request;
    try {
      const next = await loadMissionBoard(lifetime.signal);
      if (lifetime.signal.aborted || started !== request) return;
      cards.set(next);
      status.set("online");
    } catch {
      if (lifetime.signal.aborted || started !== request) return;
      status.set("offline");
    }
    timer = setTimeout(() => void refresh(), refreshMs);
  }

  const visibleCards = () => {
    const term = query().trim().toLowerCase();
    return cards().filter((card) =>
      [card.title, ...card.projects.map((project) => project.name)].some((label) =>
        label.toLowerCase().includes(term),
      ),
    );
  };

  cleanup(() => {
    lifetime.abort();
    if (timer !== undefined) clearTimeout(timer);
  });
  // Let the Captain conversation and Project registry start loading first.
  if (!sampleMissions) {
    effect(() => {
      revision?.();
      if (timer !== undefined) clearTimeout(timer);
      timer = setTimeout(() => void refresh(), 0);
    });
  }
  return { visibleCards, status, query };
}
