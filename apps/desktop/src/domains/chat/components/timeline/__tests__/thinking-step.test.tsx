import { createStore, flush } from "solid-js";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { describe, expect, it } from "vitest";
import type { ThinkingMessagePart } from "../thinking-helpers";
import { ThinkingStep } from "../thinking-step";

const thoughtForRegex = /Thought for \d+s/;

function renderThinking(
  part: Partial<ThinkingMessagePart> & { type?: "thinking" },
  opts: { isStreaming?: boolean; isLast?: boolean } = {},
) {
  const fullPart = {
    type: "thinking" as const,
    text: "thinking",
    ...part,
  };
  return render(() => (
    <ThinkingStep
      isLast={opts.isLast ?? false}
      isStreaming={opts.isStreaming ?? false}
      part={fullPart}
    />
  ));
}

describe("ThinkingStep", () => {
  it("renders 'Thinking...' while streaming and last item", () => {
    renderThinking(
      { text: "Let me think", startedAt: Date.now() },
      { isStreaming: true, isLast: true },
    );
    expect(screen.getByText("Thinking...")).toBeTruthy();
  });

  it("renders 'Thought for Xs' when endedAt set", () => {
    renderThinking({ text: "hmm", startedAt: Date.now() - 5000, endedAt: Date.now() });
    expect(screen.getByText(thoughtForRegex)).toBeTruthy();
  });

  it("expanded when streaming + last item", () => {
    const { container } = renderThinking(
      { text: "thinking", startedAt: Date.now() },
      { isStreaming: true, isLast: true },
    );
    const content = container.querySelector("[data-slot='collapsible-content']") as HTMLElement;
    expect(content.style.getPropertyValue("grid-template-rows")).toBe("1fr");
  });

  it("collapsed when not streaming", () => {
    const { container } = renderThinking({ text: "hmm", startedAt: 1, endedAt: 2 });
    const content = container.querySelector("[data-slot='collapsible-content']") as HTMLElement;
    expect(content.style.getPropertyValue("grid-template-rows")).toBe("0fr");
  });

  it("collapsed when streaming but NOT last item", () => {
    const { container } = renderThinking(
      { text: "hmm", startedAt: Date.now() },
      { isStreaming: true, isLast: false },
    );
    const content = container.querySelector("[data-slot='collapsible-content']") as HTMLElement;
    expect(content.style.getPropertyValue("grid-template-rows")).toBe("0fr");
  });

  it("toggles on click", () => {
    const { container } = renderThinking({ text: "deep", startedAt: 1, endedAt: 2 });
    const trigger = container.querySelector("[data-slot='collapsible-trigger']") as HTMLElement;
    const content = () =>
      container.querySelector("[data-slot='collapsible-content']") as HTMLElement;
    expect(content().style.getPropertyValue("grid-template-rows")).toBe("0fr");
    trigger.click();
    flush();
    expect(content().style.getPropertyValue("grid-template-rows")).toBe("1fr");
  });

  it("auto-scrolls to bottom on streamed thinking updates unless user scrolled up", async () => {
    const [state, setState] = createStore<{ part: ThinkingMessagePart }>({
      part: {
        startedAt: Date.now(),
        text: "Initial line",
        type: "thinking",
      },
    });

    const { container } = render(() => (
      <ThinkingStep isLast={true} isStreaming={true} part={state.part} />
    ));

    const scrollEl = container.querySelector("[data-slot='thinking-scroll']") as HTMLDivElement;
    expect(scrollEl).toBeTruthy();

    let height = 360;
    Object.defineProperty(scrollEl, "clientHeight", { configurable: true, get: () => 200 });
    Object.defineProperty(scrollEl, "scrollHeight", { configurable: true, get: () => height });

    setState((draft) => {
      draft.part.text += "\nSecond line";
    });
    flush();
    expect(scrollEl.scrollTop).toBe(360);

    // Clear selfScrolling with the simulated scroll event, then scroll up manually.
    fireEvent.scroll(scrollEl);
    scrollEl.scrollTop = 40;
    fireEvent.scroll(scrollEl);

    height = 520;
    setState((draft) => {
      draft.part.text += "\nThird line";
    });
    flush();
    expect(scrollEl.scrollTop).toBe(40);

    // Scrolling back near the bottom resumes auto-follow.
    scrollEl.scrollTop = 310;
    fireEvent.scroll(scrollEl);

    height = 680;
    setState((draft) => {
      draft.part.text += "\nFourth line";
    });
    flush();
    expect(scrollEl.scrollTop).toBe(680);
  });
});
