import { describe, expect, it } from "vite-plus/test";

import {
  createWakeDeliveryHandshake,
  MAX_WAKES_PER_DRAIN,
  selectWakesForDrain,
} from "../leader-wake-delivery.ts";

const wake = (prompt: string, wakeId: string | null = null) => ({ prompt, wakeId });

describe("wake delivery handshake", () => {
  it("marks a wake delivered only once a turn confirms it", () => {
    const handshake = createWakeDeliveryHandshake();

    // The wake path registers before the fork: nothing is delivered yet.
    handshake.register("mission", "wake-1");
    expect(handshake.confirm("mission")).toBe("wake-1");
    // Confirming twice cannot mark a second row.
    expect(handshake.confirm("mission")).toBeUndefined();
  });

  it("reports a dropped wake so its row stays pending", () => {
    const handshake = createWakeDeliveryHandshake();
    handshake.register("mission", "wake-1");

    expect(handshake.drop("mission")).toBe("wake-1");
    expect(handshake.isPending("mission")).toBe(false);
  });

  it("keeps a burst of wakes in arrival order", () => {
    const handshake = createWakeDeliveryHandshake();
    handshake.register("mission", "wake-1");
    handshake.register("mission", "wake-2");

    expect(handshake.confirm("mission")).toBe("wake-1");
    expect(handshake.confirm("mission")).toBe("wake-2");
    expect(handshake.confirm("mission")).toBeUndefined();
  });

  it("keeps workspaces independent", () => {
    const handshake = createWakeDeliveryHandshake();
    handshake.register("mission-a", "wake-a");

    expect(handshake.confirm("mission-b")).toBeUndefined();
    expect(handshake.confirm("mission-a")).toBe("wake-a");
  });
});

describe("selectWakesForDrain", () => {
  it("delivers queued briefs before durable pending ones", () => {
    const selection = selectWakesForDrain({
      pending: [wake("durable", "wake-d")],
      queued: [wake("queued", "wake-q")],
    });

    expect(selection.deliver.map((entry) => entry.prompt)).toEqual(["queued", "durable"]);
    expect(selection.remaining).toBe(0);
  });

  it("caps one drain and reports what is left instead of dropping it", () => {
    const selection = selectWakesForDrain({
      pending: [wake("d1", "w1"), wake("d2", "w2")],
      queued: [wake("q1", "w3"), wake("q2", "w4")],
    });

    expect(selection.deliver).toHaveLength(MAX_WAKES_PER_DRAIN);
    expect(selection.remaining).toBe(1);
  });

  it("delivers nothing when no brief exists", () => {
    expect(selectWakesForDrain({ pending: [], queued: [] })).toEqual({
      deliver: [],
      remaining: 0,
    });
  });
});
