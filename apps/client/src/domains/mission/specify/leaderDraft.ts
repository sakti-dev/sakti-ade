import { Storage } from "nsh";
import type { SubmitMissionTurn } from "~/contracts/specify";
import { bounded, bytes, nonblank, record, selection, uuid } from "../wire";
import { KiB, type Scope } from "./wire";

type Draft = Omit<SubmitMissionTurn, "request_id"> & { request_id: string | null };

export const draftKey = (m: Scope) => "sakti.leader." + m.mission_id + "." + m.conversation_id;

// A quick leave/reopen must not read behind an earlier write. A failed write
// cannot poison subsequent saves. No automatic POST or cross-Mission fallback.
let writes = Promise.resolve();
export function saveDraft(key: string, draft: Draft) {
  const value = draft.text || draft.selection ? JSON.stringify(draft) : "";
  const saved = writes.then(async () => {
    await Storage.setItem(key, value);
  });
  writes = saved.catch(() => {});
  return saved;
}

export async function readDraft(key: string): Promise<Draft | null> {
  await writes;
  const value = await Storage.getItem(key);
  if (!value || bytes(value) > 64 * KiB) return null;
  try {
    const x: unknown = JSON.parse(value);
    if (
      record(x) &&
      bounded(x.text, 8 * KiB) &&
      (x.request_id === null || (uuid(x.request_id) && nonblank(x.text, 8 * KiB))) &&
      (x.selection === null || selection(x.selection))
    )
      return { request_id: x.request_id, text: x.text, selection: x.selection };
  } catch {
    // Malformed local data is never replayed.
  }
  return null;
}
