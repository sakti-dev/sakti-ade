import { cleanup, effect, signal, untracked } from "nsh";
import { listProposals } from "~/domains/mission/api";
import type { Proposal } from "~/domains/mission/wire";

export function useCaptainProposals(enabled: () => boolean) {
  const byTurn = signal<Map<string, Proposal>>(new Map());
  const life = new AbortController();
  let observing = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  cleanup(() => {
    clearTimeout(timer);
    life.abort();
  });

  async function refresh() {
    if (observing || life.signal.aborted || !enabled()) return;
    clearTimeout(timer);
    observing = true;
    let after: string | undefined;
    const cursors = new Set<string>();
    const rows = new Map<string, Proposal>();
    const signal = AbortSignal.any([life.signal, AbortSignal.timeout(5000)]);
    try {
      do {
        const page = await listProposals(undefined, signal, after);
        if (life.signal.aborted) return;
        for (const proposal of page.rows) {
          if (rows.has(proposal.origin_request_id)) throw new Error("Duplicate proposal origin");
          rows.set(proposal.origin_request_id, proposal);
        }
        after = page.next ?? undefined;
        if (after) {
          if (cursors.has(after)) throw new Error("Repeated proposal cursor");
          cursors.add(after);
        }
      } while (after);
      byTurn.set(rows);
    } catch {
      // Leave previously verified proposals visible through an observation failure.
    } finally {
      observing = false;
      if (!life.signal.aborted && enabled()) timer = setTimeout(() => void refresh(), 1200);
    }
  }

  effect(() => {
    if (enabled()) untracked(() => void refresh());
    else clearTimeout(timer);
  });
  return (id: string) => byTurn().get(id);
}
