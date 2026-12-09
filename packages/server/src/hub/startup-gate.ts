/**
 * One-shot completion gate. `wait()` resolves once `open()` has been called, so
 * work that must not start before a background pass finishes can await it
 * without re-running that pass. Opening twice is a no-op, and a wait that
 * arrives after the open resolves immediately.
 *
 * `waitBounded` exists because that background pass can hang (a wedged setup
 * child, a fork the scope never scheduled). An unbounded wait then blocks the
 * caller forever with nothing to show the user, so callers that must keep
 * serving requests use the bounded form and log the timeout.
 */
export interface CompletionGate {
  readonly isOpen: () => boolean;
  readonly open: () => void;
  readonly wait: () => Promise<void>;
  /** Resolves `true` once open, or `false` when `timeoutMs` elapsed first. */
  readonly waitBounded: (timeoutMs: number) => Promise<boolean>;
}

export const createCompletionGate = (): CompletionGate => {
  let isOpen = false;
  const waiters = new Set<() => void>();
  return {
    isOpen: () => isOpen,
    open: () => {
      if (isOpen) {
        return;
      }
      isOpen = true;
      for (const release of [...waiters]) {
        waiters.delete(release);
        release();
      }
    },
    wait: async () => {
      if (isOpen) {
        return;
      }
      await new Promise<void>((resolve) => {
        waiters.add(resolve);
      });
    },
    waitBounded: async (timeoutMs) => {
      if (isOpen) {
        return true;
      }
      return new Promise<boolean>((resolve) => {
        const timer = setTimeout(() => {
          waiters.delete(release);
          resolve(false);
        }, timeoutMs);
        const release = (): void => {
          clearTimeout(timer);
          resolve(true);
        };
        waiters.add(release);
      });
    },
  };
};
