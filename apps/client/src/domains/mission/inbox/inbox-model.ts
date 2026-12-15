import { columns, type MissionCard } from "./board-api";

export const inboxColumns = [...columns, ["archived", "Archived"]] as const;
export type InboxColumn = (typeof inboxColumns)[number][0];

export type InboxMission = Omit<MissionCard, "column"> & {
  column: InboxColumn;
  attentionLabel?: string;
  description?: string;
  phase?: string;
  worktree?: string;
};
