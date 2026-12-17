import { Storage } from "nsh";
import type { SubmitMissionTurn } from "~/contracts/specify";
import { bounded, bytes, nonblank, record, selection, uuid } from "../wire";
import { KiB, type Scope } from "./wire";

type Composer = Pick<SubmitMissionTurn, "text" | "selection">;
type Draft = Omit<SubmitMissionTurn, "request_id"> & {
  request_id: string | null;
  composer?: Composer;
};

function composer(value: unknown): value is Composer & Record<string, unknown> {
  return (
    record(value) &&
    bounded(value.text, 8 * KiB) &&
    (value.selection === null || selection(value.selection))
  );
}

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
      composer(x) &&
      (x.request_id === null || (uuid(x.request_id) && nonblank(x.text, 8 * KiB))) &&
      (x.recovery_build_id === undefined || uuid(x.recovery_build_id)) &&
      (x.composer === undefined || composer(x.composer))
    )
      return {
        request_id: x.request_id,
        text: x.text,
        selection: x.selection,
        recovery_build_id: x.recovery_build_id,
        composer: x.composer,
      };
  } catch {
    // Malformed local data is never replayed.
  }
  return null;
}
