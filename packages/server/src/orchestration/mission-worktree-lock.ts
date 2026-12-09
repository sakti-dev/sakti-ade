import { Semaphore } from "effect";

/**
 * One writer at a time in a Mission's own worktree.
 *
 * A merge, a contract freeze (`launch_workers`) and a spec commit (run start,
 * resume) all run git commands in the same checkout; interleaved, one writer's
 * files land in another's commit and the worker branches inherit a half-written
 * spec. The scheduler's merge and the hub's `launch_workers` share this
 * registry, so the lock holds across both callers.
 *
 * Not reentrant: taking the key while already holding it deadlocks.
 */
const locks = new Map<string, Semaphore.Semaphore>();

export const missionWorktreeLock = (
  missionWorkspaceId: string
): Semaphore.Semaphore => {
  const existing = locks.get(missionWorkspaceId);
  if (existing !== undefined) {
    return existing;
  }
  const created = Semaphore.makeUnsafe(1);
  locks.set(missionWorkspaceId, created);
  return created;
};
