import { describe, expect, it } from "vite-plus/test";

import { LeaderWakeQueue } from "../leader-wake-queue.ts";

describe("LeaderWakeQueue", () => {
  it("hands wakes back in arrival order when the Leader frees up", () => {
    const queue = new LeaderWakeQueue();
    expect(queue.size("mission-1")).toBe(0);

    queue.enqueue("mission-1", "brief: worker a struggling", "wake-1");
    queue.enqueue("mission-1", "brief: worker b out of scope");

    expect(queue.size("mission-1")).toBe(2);
    expect(queue.dequeue("mission-1")).toStrictEqual({
      prompt: "brief: worker a struggling",
      wakeId: "wake-1",
    });
    expect(queue.dequeue("mission-1")).toStrictEqual({
      prompt: "brief: worker b out of scope",
      wakeId: null,
    });
    expect(queue.dequeue("mission-1")).toBeNull();
    expect(queue.size("mission-1")).toBe(0);
  });

  it("keeps Missions independent and clears on demand", () => {
    const queue = new LeaderWakeQueue();
    queue.enqueue("mission-1", "one");
    queue.enqueue("mission-2", "two");

    queue.clear("mission-1");
    expect(queue.dequeue("mission-1")).toBeNull();
    expect(queue.dequeue("mission-2")?.prompt).toBe("two");
  });

  it("drops the oldest wake past capacity so a busy Leader is not flooded", () => {
    const queue = new LeaderWakeQueue({ capacity: 3 });
    expect(queue.enqueue("mission-1", "wake 1")).toBe(true);
    expect(queue.enqueue("mission-1", "wake 2")).toBe(true);
    expect(queue.enqueue("mission-1", "wake 3")).toBe(true);

    // Overflow: the oldest brief is the stalest context, so it goes first.
    expect(queue.enqueue("mission-1", "wake 4")).toBe(false);
    expect(queue.size("mission-1")).toBe(3);
    expect(queue.dequeue("mission-1")?.prompt).toBe("wake 2");
    expect(queue.dequeue("mission-1")?.prompt).toBe("wake 3");
    expect(queue.dequeue("mission-1")?.prompt).toBe("wake 4");
  });
});
