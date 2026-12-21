// One lifetime per mounted (conversation, operation). Even a transport that
// resolves after abort cannot publish into a newly selected operation.
import { loadRawPage, type RawTimelinePage } from "./context-api";

export type RawState = {
  page: RawTimelinePage | null | undefined; // null = route/operation missing (404)
  busy: boolean;
  failed: boolean;
};
export function rawReader(id: string, change: (state: RawState) => void, load = loadRawPage) {
  const owner = new AbortController();
  let page: RawState["page"];
  let busy = false;
  async function read() {
    if (owner.signal.aborted || busy) return;
    // A cursor of null means caught up *at that read*, not end of turn.
    const after = page?.events.at(-1)?.seq ?? 0;
    busy = true;
    change({ page, busy, failed: false });
    let failed = false;
    try {
      const result = await load(id, owner.signal, after);
      if (owner.signal.aborted) return;
      if (page?.capture_status === "recorded") {
        if (!result || result.capture_status !== "recorded" ||
          (page.runtime !== null && result.runtime !== page.runtime) ||
          page.events.length + result.events.length > 4096 ||
          (result.events[0] && result.events[0].seq <= after)) {
          throw new Error("Capture changed during paging");
        }
        page = { ...result, events: [...page.events, ...result.events] };
      } else {
        page = result;
      }
    } catch {
      failed = true;
    } finally {
      busy = false;
    }
    if (!owner.signal.aborted) change({ page, busy, failed });
  }
  return { read, dispose: () => owner.abort() };
}
