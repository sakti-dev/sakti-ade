import { request } from "../api";
import { record, uuid } from "../wire";

export const columns = [
  ["todo", "Todo"],
  ["in_progress", "In Progress"],
  ["in_review", "In Review"],
  ["done", "Done"],
] as const;

type Column = (typeof columns)[number][0];
export type MissionCard = {
  mission_id: string;
  title: string;
  column: Column;
  projects: { name: string }[];
  needs_attention: boolean;
  phase?: string;
};

function isCard(value: unknown): value is MissionCard {
  return (
    record(value) &&
    uuid(value.mission_id) &&
    typeof value.title === "string" &&
    columns.some(([key]) => key === value.column) &&
    typeof value.needs_attention === "boolean" &&
    (value.phase === undefined || typeof value.phase === "string") &&
    Array.isArray(value.projects) &&
    value.projects.every((project: unknown) => record(project) && typeof project.name === "string")
  );
}

export async function loadMissionBoard(signal: AbortSignal) {
  const cards = new Map<string, MissionCard>();
  const cursors = new Set<string>();
  let cursor: string | null = null;
  do {
    const suffix = cursor === null ? "" : "&after=" + encodeURIComponent(cursor);
    const page = await request("/v1/missions?view=board&limit=100" + suffix, signal, [200]);
    if (
      !record(page) ||
      !Array.isArray(page.cards) ||
      !page.cards.every(isCard) ||
      (page.next_cursor !== null && (typeof page.next_cursor !== "string" || !page.next_cursor))
    ) {
      throw new Error("Invalid Mission board response");
    }
    for (const card of page.cards) cards.set(card.mission_id, card);
    cursor = page.next_cursor;
    if (cursor !== null) {
      if (cursors.has(cursor) || !page.cards.length)
        throw new Error("Invalid Mission board cursor");
      cursors.add(cursor);
    }
  } while (cursor !== null);
  return [...cards.values()];
}
