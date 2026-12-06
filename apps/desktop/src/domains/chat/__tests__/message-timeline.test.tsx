import { render } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { describe, expect, it, vi } from "vitest";

import { MessageTimeline } from "../components/message-timeline";
import { createSessionStore } from "../stores/session-store";
import type { UIMessage } from "../types";

// Ensure ResizeObserver and clientHeight are available in jsdom
if (typeof globalThis.ResizeObserver === "undefined") {
  globalThis.ResizeObserver = class ResizeObserver {
    observe = vi.fn();
    unobserve = vi.fn();
    disconnect = vi.fn();
  };
}

Object.defineProperty(HTMLElement.prototype, "clientHeight", {
  configurable: true,
  value: 600,
});

const makeUserMessage = (id: string, content: string): UIMessage => ({
  content,
  id,
  isStreaming: false,
  parts: [{ type: "text", text: content }],
  role: "user",
  timestamp: 1000,
});

const makeAssistantMessage = (id: string, isStreaming = true): UIMessage => ({
  content: "",
  id,
  isStreaming,
  parts: [],
  role: "assistant",
  timestamp: 1001,
});

describe("MessageTimeline", () => {
  it("streams deltas into the active turn and keeps settled turn DOM nodes stable", async () => {
    const { store, actions } = createSessionStore();

    actions.startTurn(makeUserMessage("u1", "First question"));
    actions.addAssistantMessage(makeAssistantMessage("a1", false));
    actions.appendTextToken("a1", "Settled answer");
    actions.finalizeMessage("a1");
    actions.finalizeTurn(1500);
    flush();

    const { container } = render(() => (
      <MessageTimeline sessionId="s1" turns={() => store.turns} />
    ));

    const firstTurnEl =
      container.querySelector('[data-turn-id="u1"]') ??
      container.querySelector("[data-turn-id]");
    expect(firstTurnEl).not.toBeNull();
    expect(container.textContent).toContain("First question");
    expect(container.textContent).toContain("Settled answer");

    // Start a second turn and stream deltas into it
    actions.startTurn(makeUserMessage("u2", "Second question"));
    actions.addAssistantMessage(makeAssistantMessage("a2", true));
    actions.appendTextToken("a2", "Streaming ");
    actions.appendTextToken("a2", "delta");
    flush();

    await Promise.resolve();

    expect(container.textContent).toContain("Second question");
    expect(container.textContent).toContain("Streaming delta");

    // The settled first turn DOM node should be the exact same reference
    const firstTurnElAfter = container.querySelector(
      `[data-turn-id="${store.turns[0]!.id}"]`
    );
    expect(firstTurnElAfter).toBe(firstTurnEl);

    // Its Velomark/Markdown child node should also be the exact same DOM node (0 remounts)
    const firstMarkdownEl = firstTurnEl?.querySelector(
      '[data-component="markdown"]'
    );
    expect(firstMarkdownEl).not.toBeNull();
    expect(firstTurnElAfter?.querySelector('[data-component="markdown"]')).toBe(
      firstMarkdownEl
    );
  });
});
