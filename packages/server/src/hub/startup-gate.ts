import { once } from "node:events";

/**
 * One-shot completion gate. `wait()` resolves once `open()` has been called, so
 * work that must not start before a background pass finishes can await it
 * without re-running that pass. Opening twice is a no-op, and a wait that
 * arrives after the open resolves immediately.
 */
export interface CompletionGate {
  readonly open: () => void;
  readonly wait: () => Promise<void>;
}

export const createCompletionGate = (): CompletionGate => {
  const opened = new EventTarget();
  let isOpen = false;
  return {
    open: () => {
      if (isOpen) {
        return;
      }
      isOpen = true;
      opened.dispatchEvent(new Event("open"));
    },
    wait: async () => {
      if (isOpen) {
        return;
      }
      await once(opened, "open");
    },
  };
};
