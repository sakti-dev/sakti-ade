import { flush } from "solid-js";
import { describe, expect, it, vi } from "vitest";

import { createSessionStore } from "../stores/session-store";
import { createTokenBatcher } from "../stores/token-batcher";
import type { UIMessage } from "../types";

const makeUserMessage = (id: string, content: string): UIMessage => ({
  content,
  id,
  isStreaming: false,
  parts: [{ type: "text", text: content }],
  role: "user",
  timestamp: 1000,
});

const makeAssistantMessage = (id: string): UIMessage => ({
  content: "",
  id,
  isStreaming: true,
  parts: [],
  role: "assistant",
  timestamp: 1001,
});

describe("session-store", () => {
  it("tracks Turn userMessage, intermediates, and summary with O(1) message lookup", () => {
    const { store, actions } = createSessionStore();

    actions.startTurn(makeUserMessage("u1", "Hello"));
    expect(store.turns).toHaveLength(1);
    expect(store.turns[0]?.userMessage?.content).toBe("Hello");
    expect(store.turns[0]?.working).toBe(true);

    actions.addAssistantMessage(makeAssistantMessage("a1"));
    expect(store.turns[0]?.summary?.id).toBe("a1");
    expect(store.turns[0]?.intermediates).toHaveLength(0);

    actions.appendTextToken("a1", "First ");
    actions.appendTextToken("a1", "response");
    flush();
    expect(store.turns[0]?.summary?.content).toBe("First response");

    // Adding a second assistant message demotes a1 to intermediates
    actions.addAssistantMessage(makeAssistantMessage("a2"));
    expect(store.turns[0]?.intermediates).toHaveLength(1);
    expect(store.turns[0]?.intermediates[0]?.id).toBe("a1");
    expect(store.turns[0]?.summary?.id).toBe("a2");

    // Both a1 (in intermediates) and a2 (in summary) are still addressable by msgId
    actions.appendTextToken("a2", "Final summary");
    flush();
    expect(store.turns[0]?.summary?.content).toBe("Final summary");

    actions.finalizeMessage("a2");
    actions.finalizeTurn(2000);
    flush();
    expect(store.turns[0]?.working).toBe(false);
    expect(store.turns[0]?.endedAt).toBe(2000);
  });

  it("mutates thinking and tool_call parts in place to preserve references", () => {
    const { store, actions } = createSessionStore();
    actions.startTurn(makeUserMessage("u1", "Run tool"));
    actions.addAssistantMessage(makeAssistantMessage("a1"));

    actions.appendThinkingToken("a1", "Thinking...");
    flush();
    const thinkingPart = store.turns[0]?.summary?.parts[0];
    actions.appendThinkingToken("a1", " more");
    flush();
    expect(store.turns[0]?.summary?.parts[0]).toBe(thinkingPart);

    actions.addToolCall("a1", "tc1", "read_file", { path: "README.md" });
    flush();
    const toolPart = store.turns[0]?.summary?.parts[1];
    actions.completeToolCall("a1", "tc1", "ok", false);
    flush();
    expect(store.turns[0]?.summary?.parts[1]).toBe(toolPart);
    expect(store.turns[0]?.summary?.parts[1]).toMatchObject({
      result: "ok",
      status: "done",
      type: "tool_call",
    });
  });
});

describe("token-batcher", () => {
  it("buffers text deltas per messageId and flushes once per microtask", async () => {
    const onFlush = vi.fn();
    const batcher = createTokenBatcher(onFlush);

    batcher.append("m1", "Hel");
    batcher.append("m1", "lo ");
    batcher.append("m2", "World");
    batcher.append("m1", "!");

    expect(onFlush).not.toHaveBeenCalled();

    await Promise.resolve();

    expect(onFlush).toHaveBeenCalledTimes(2);
    expect(onFlush).toHaveBeenNthCalledWith(1, "m1", "Hello !");
    expect(onFlush).toHaveBeenNthCalledWith(2, "m2", "World");

    batcher.dispose();
  });
});
