/**
 * Worker prompts that arrive while their workspace already has an active turn.
 *
 * A worker's turn can end while the next prompt (a steer, a retry's first
 * turn, a mission wake) is already in flight; dropping it used to wedge the
 * attempt in `starting` forever. Prompts queue per workspace and the turn-end
 * path delivers them in order. Bounded: an overflowing workspace keeps the
 * newest prompts and reports how many it dropped, instead of growing without
 * limit behind a hung harness.
 */

/** Prompts one workspace may hold before the oldest is dropped. */
export const WORKER_PROMPT_QUEUE_CAP = 3;

export interface WorkerPromptQueueResult {
  /** How many prompts were dropped to make room for this one (0 or 1). */
  readonly dropped: number;
  /** Prompts now waiting for the workspace. */
  readonly size: number;
}

export class WorkerPromptQueue {
  private readonly byWorkspace = new Map<string, string[]>();

  /** Appends one prompt, dropping the oldest once the cap is reached. */
  enqueue(workspaceId: string, prompt: string): WorkerPromptQueueResult {
    const pending = this.byWorkspace.get(workspaceId) ?? [];
    let dropped = 0;
    if (pending.length >= WORKER_PROMPT_QUEUE_CAP) {
      pending.shift();
      dropped = 1;
    }
    pending.push(prompt);
    this.byWorkspace.set(workspaceId, pending);
    return { dropped, size: pending.length };
  }

  /** Removes and returns the next prompt for `workspaceId`, if any. */
  dequeue(workspaceId: string): string | null {
    const pending = this.byWorkspace.get(workspaceId);
    if (pending === undefined || pending.length === 0) {
      this.byWorkspace.delete(workspaceId);
      return null;
    }
    const prompt = pending.shift() ?? null;
    if (pending.length === 0) {
      this.byWorkspace.delete(workspaceId);
    }
    return prompt;
  }

  /** Forgets every queued prompt for `workspaceId` (its worker was released). */
  clear(workspaceId: string): void {
    this.byWorkspace.delete(workspaceId);
  }

  /** How many prompts wait for `workspaceId`. */
  size(workspaceId: string): number {
    return this.byWorkspace.get(workspaceId)?.length ?? 0;
  }
}
