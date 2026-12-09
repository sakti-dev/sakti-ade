import { describe, expect, it } from "vite-plus/test";

import { createCompletionGate } from "../startup-gate.ts";

/** Lets queued microtasks run, so an unblocked `wait()` can settle. */
const flushMicrotasks = async (): Promise<void> => {
  await Promise.resolve();
};

describe("createCompletionGate", () => {
  it("keeps a waiter pending until the gate opens", async () => {
    const gate = createCompletionGate();
    const states: string[] = [];
    const waiter = (async () => {
      await gate.wait();
      states.push("resolved");
    })();

    await flushMicrotasks();
    expect(states).toEqual([]);

    gate.open();
    await waiter;
    expect(states).toEqual(["resolved"]);
  });

  it("releases every waiter registered before the open", async () => {
    const gate = createCompletionGate();
    const settled: number[] = [];
    const waiters = [0, 1, 2].map(async (index) => {
      await gate.wait();
      settled.push(index);
    });

    await flushMicrotasks();
    expect(settled).toEqual([]);

    gate.open();
    await Promise.all(waiters);
    expect(settled).toEqual([0, 1, 2]);
  });

  it("resolves a wait that arrives after the open, and tolerates a second open", async () => {
    const gate = createCompletionGate();
    gate.open();
    gate.open();

    await expect(gate.wait()).resolves.toBeUndefined();
  });
});

describe("createCompletionGate.waitBounded", () => {
  it("reports the open instead of waiting", async () => {
    const gate = createCompletionGate();
    gate.open();

    await expect(gate.waitBounded(50)).resolves.toBe(true);
    expect(gate.isOpen()).toBe(true);
  });

  it("gives up after the timeout so a hung pass cannot block the caller", async () => {
    const gate = createCompletionGate();

    // A recovery fiber that never opens (or was never scheduled) must not hold
    // `workspace.resume` forever.
    await expect(gate.waitBounded(20)).resolves.toBe(false);
    expect(gate.isOpen()).toBe(false);
  });

  it("releases a bounded waiter when the gate opens later", async () => {
    const gate = createCompletionGate();
    const settled = gate.waitBounded(5_000);
    gate.open();

    await expect(settled).resolves.toBe(true);
  });
});
