import type { LeaderWake } from "../orchestration/leader-wake-queue.ts";

/**
 * How many Leader wake briefs one turn-end drain may deliver. A wake storm
 * (several workers failing in one settlement pass, or a crash that left many
 * briefs `pending`) must not turn into an unbounded turn storm, so the drain
 * stops here and reports what it left behind instead of dropping it silently.
 */
export const MAX_WAKES_PER_DRAIN = 3;

/**
 * Handshake between "a durable wake row exists" and "a turn is actually running
 * for it".
 *
 * `startMissionTurn` forks, so a caller cannot know when (or whether) the turn
 * reached `createTurn`. Mirroring the worker `dispatchAttempts` map, the wake
 * path registers the id *before* forking, `startTurn` confirms it once the turn
 * exists, and the drop path (workspace already has an active turn) reports the
 * id back so the row stays `pending` for the next drain. Without this, a brief
 * was marked delivered the moment a fiber was created — delivered-then-lost.
 *
 * A drain may fork several turns at once, so registrations are kept per
 * workspace in arrival order. A defect between register and confirm (a
 * `createTurn` failure) can leave a stale id: the next confirm then marks that
 * row delivered while its own row stays `pending` and is redelivered, so the
 * delivery guarantee is at-least-once, never silent loss.
 */
export interface WakeDeliveryHandshake {
  /** Removes and returns the oldest wake id once a turn exists for it. */
  readonly confirm: (workspaceId: string) => string | undefined;
  /** Removes and returns the oldest wake id when no turn was created. */
  readonly drop: (workspaceId: string) => string | undefined;
  /** True while a registered wake is still waiting for its turn. */
  readonly isPending: (workspaceId: string) => boolean;
  /** Remembers the durable row a forked turn is about to carry. */
  readonly register: (workspaceId: string, wakeId: string) => void;
}

export const createWakeDeliveryHandshake = (): WakeDeliveryHandshake => {
  const pending = new Map<string, string[]>();
  const take = (workspaceId: string): string | undefined => {
    const ids = pending.get(workspaceId);
    if (ids === undefined || ids.length === 0) {
      return undefined;
    }
    const [oldest, ...rest] = ids;
    if (rest.length === 0) {
      pending.delete(workspaceId);
    } else {
      pending.set(workspaceId, rest);
    }
    return oldest;
  };
  return {
    confirm: take,
    drop: take,
    isPending: (workspaceId) => pending.has(workspaceId),
    register: (workspaceId, wakeId) => {
      const ids = pending.get(workspaceId) ?? [];
      ids.push(wakeId);
      pending.set(workspaceId, ids);
    },
  };
};

export interface WakeDrainSelection {
  /** Briefs this drain delivers, queued-in-memory ones first. */
  readonly deliver: readonly LeaderWake[];
  /** Briefs still undelivered after the drain; `0` means the queue is empty. */
  readonly remaining: number;
}

/**
 * The wakes one turn-end drain delivers: the briefs that arrived while the
 * Leader was busy (in-memory queue, oldest first), then the durable rows a
 * restart or a dropped wake left `pending`, up to `MAX_WAKES_PER_DRAIN`.
 *
 * The remainder is reported rather than discarded: a drain that silently
 * dropped wakes 9..N is how the boot redrive's cap lost escalations.
 */
export const selectWakesForDrain = (input: {
  readonly pending: readonly LeaderWake[];
  readonly queued: readonly LeaderWake[];
}): WakeDrainSelection => {
  const all = [...input.queued, ...input.pending];
  const deliver = all.slice(0, MAX_WAKES_PER_DRAIN);
  return { deliver, remaining: all.length - deliver.length };
};
