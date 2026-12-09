import { describe, expect, it } from "vite-plus/test";

import {
  WORKER_PROMPT_QUEUE_CAP,
  WorkerPromptQueue,
} from "../worker-prompt-queue.ts";

describe("worker prompt queue", () => {
  it("delivers queued prompts first in, first out", () => {
    const queue = new WorkerPromptQueue();
    queue.enqueue("w", "first");
    queue.enqueue("w", "second");

    expect(queue.dequeue("w")).toBe("first");
    expect(queue.dequeue("w")).toBe("second");
    expect(queue.dequeue("w")).toBeNull();
  });

  it("keeps the newest prompts and reports the drop when full", () => {
    const queue = new WorkerPromptQueue();
    for (let index = 1; index <= WORKER_PROMPT_QUEUE_CAP; index += 1) {
      expect(queue.enqueue("w", `prompt-${index}`).dropped).toBe(0);
    }

    const overflow = queue.enqueue("w", "newest");
    expect(overflow).toEqual({ dropped: 1, size: WORKER_PROMPT_QUEUE_CAP });
    expect(queue.size("w")).toBe(WORKER_PROMPT_QUEUE_CAP);
    expect(queue.dequeue("w")).toBe("prompt-2");
  });

  it("keeps workspaces independent", () => {
    const queue = new WorkerPromptQueue();
    queue.enqueue("a", "a-1");
    queue.enqueue("b", "b-1");

    expect(queue.dequeue("a")).toBe("a-1");
    expect(queue.size("a")).toBe(0);
    expect(queue.size("b")).toBe(1);
  });

  it("clear forgets every prompt for one workspace", () => {
    const queue = new WorkerPromptQueue();
    queue.enqueue("w", "one");
    queue.enqueue("w", "two");

    queue.clear("w");

    expect(queue.size("w")).toBe(0);
    expect(queue.dequeue("w")).toBeNull();
  });
});
