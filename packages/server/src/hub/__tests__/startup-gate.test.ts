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
