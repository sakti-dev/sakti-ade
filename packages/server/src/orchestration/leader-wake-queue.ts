/**
 * Bounded FIFO of Leader wake prompts per Mission.
 *
 * `wakeLeader` starts a turn in the Mission workspace, which is silently
 * dropped when the Leader already has an active turn. A wake carries an
 * intervention brief (watchdog alert, breaker escalation, worker question)
 * that stays relevant after the current turn ends, so instead of dropping it
 * the hub queues it here and delivers the next brief once the Leader frees
 * up. The queue is capped: an overflow drops the OLDEST brief, because the
 * oldest brief references the stalest worker state.
 */

const DEFAULT_CAPACITY = 3;

export interface LeaderWake {
  readonly prompt: string;
  /** Durable brief row this prompt came from, when it has one. */
  readonly wakeId: string | null;
}

export interface LeaderWakeQueueOptions {
  /** Maximum queued briefs per Mission; the oldest is dropped on overflow. */
  readonly capacity?: number;
}

export class LeaderWakeQueue {
  private readonly queues = new Map<string, LeaderWake[]>();
  private readonly capacity: number;

  constructor(options: LeaderWakeQueueOptions = {}) {
    this.capacity = options.capacity ?? DEFAULT_CAPACITY;
  }

  /**
   * Queues one brief. Returns true when it fit or was queued; false when the
   * queue was full and this brief replaced the oldest entry.
   */
  readonly enqueue = (
    missionWorkspaceId: string,
    prompt: string,
    wakeId: string | null = null,
  ): boolean => {
    const queue = this.queues.get(missionWorkspaceId) ?? [];
    const overflow = queue.length >= this.capacity;
    const wake: LeaderWake = { prompt, wakeId };
    const next = overflow ? [...queue.slice(1), wake] : [...queue, wake];
    this.queues.set(missionWorkspaceId, next);
    return !overflow;
  };

  /** Next brief in arrival order, or null when the Mission has none queued. */
  readonly dequeue = (missionWorkspaceId: string): LeaderWake | null => {
    const queue = this.queues.get(missionWorkspaceId);
    if (queue === undefined || queue.length === 0) {
      return null;
    }
    const [next, ...rest] = queue;
    if (rest.length === 0) {
      this.queues.delete(missionWorkspaceId);
    } else {
      this.queues.set(missionWorkspaceId, rest);
    }
    return next ?? null;
  };

  /** Queued briefs for one Mission. */
  readonly size = (missionWorkspaceId: string): number =>
    this.queues.get(missionWorkspaceId)?.length ?? 0;

  /** Drops every queued brief of one Mission (run finished, gate settled). */
  readonly clear = (missionWorkspaceId: string): void => {
    this.queues.delete(missionWorkspaceId);
  };
}
