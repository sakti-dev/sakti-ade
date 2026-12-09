import type { JSX } from "@solidjs/web";
import { type Component, createMemo, For } from "solid-js";

import { Markdown } from "~/domains/chat/components/markdown";
import type { MessagePart } from "~/domains/chat/types";
import { cn } from "~/shared/lib/cn";

import { Part, resolvePartStreaming } from "../parts/message-part";
import { ToolLine, ToolPartIcon } from "../tools/tool-line";
import { ExploreStep } from "./explore-step";
import { ThinkingStep } from "./thinking-step";
import { groupTimelineParts, type TimelineItem } from "./timeline-grouping";
import { TimelineStep } from "./timeline-step";

export interface TimelineRendererProps {
  class?: string;
  isStreaming: boolean;
  parts: MessagePart[];
  size?: "default" | "compact";
}

/**
 * Reuse "single" item wrappers across recomputations, keyed by their underlying
 * part reference, so `<For>` (which reconciles by item reference) keeps existing
 * step nodes mounted. Explore-group wrappers are returned fresh on each
 * recompute (they have no mount animation, and auto-expand re-applies on
 * remount), so we don't fight their growing membership.
 */
function useStableItems() {
  const singleCache = new WeakMap<
    MessagePart,
    { kind: "single"; part: MessagePart }
  >();
  return (parts: MessagePart[]): TimelineItem[] => {
    const grouped = groupTimelineParts(parts);
    return grouped.map((item) => {
      if (item.kind === "single") {
        let cached = singleCache.get(item.part);
        if (!cached) {
          cached = { kind: "single", part: item.part };
          singleCache.set(item.part, cached);
        }
        return cached;
      }
      return item;
    });
  };
}

function renderTimelineItem(
  item: TimelineItem,
  isLast: () => boolean,
  isStreaming: () => boolean,
  size: () => "default" | "compact"
): JSX.Element {
  const compact = () => size() === "compact";
  if (item.kind === "explore") {
    return (
      <ExploreStep
        isLast={isLast()}
        isStreaming={isStreaming()}
        parts={item.parts}
      />
    );
  }
  const part = item.part;
  if (part.type === "thinking" && part.text.trim() !== "") {
    return (
      <ThinkingStep isLast={isLast()} isStreaming={isStreaming()} part={part} />
    );
  }
  if (part.type === "tool_call") {
    return (
      <TimelineStep
        icon={<ToolPartIcon part={part} />}
        isLast={isLast()}
        size={size()}
      >
        <ToolLine
          class={compact() ? "py-0.5 text-xs" : "pt-0"}
          part={part}
          showIcon={false}
        />
      </TimelineStep>
    );
  }
  if (part.type === "text" && part.text.trim() !== "") {
    // Text is the assistant's prose — the answer itself, not a footnote. Render
    // it prominent (normal foreground) rather than muted. A small rounded marker
    // (same as om) sits in the icon column for visual consistency
    // with the other steps; the trailing answer (isLast) gets no connector.
    return (
      <TimelineStep icon={null} isLast={isLast()} size={size()}>
        <div class={compact() ? "pb-0.5" : "pb-1"}>
          <Markdown
            class={compact() ? "prose-p:m-0 text-xs" : "prose-p:m-0"}
            isStreaming={resolvePartStreaming(part, isStreaming())}
            text={part.text}
          />
        </div>
      </TimelineStep>
    );
  }
  if (part.type === "notice") {
    // Durable divider (e.g. `/compact`): full-width centered hairline, never a
    // timeline step with an icon column.
    return <Part isStreaming={false} part={part} />;
  }
  // om_marker and any other registered part type: render via the
  // shared part registry so they stay visible inside the timeline instead of
  // being silently dropped. (Thinking/text with empty text fall through here
  // too and render nothing, since no component is registered for "empty".)
  if (part.type === "om_marker") {
    return (
      <TimelineStep icon={null} isLast={isLast()}>
        <Part
          isStreaming={resolvePartStreaming(part, isStreaming())}
          part={part}
        />
      </TimelineStep>
    );
  }
  return null;
}

export const TimelineRenderer: Component<TimelineRendererProps> = (props) => {
  const buildItems = useStableItems();
  const items = createMemo(() => buildItems(props.parts));
  const lastIndex = createMemo(() => items().length - 1);

  return (
    <div
      class={cn("flex flex-col", props.class)}
      data-component="timeline-renderer"
    >
      <For each={items()}>
        {(item, index) => {
          // isLast is reactive so the connector line updates when steps are
          // appended, without re-running this callback (the item reference is
          // stable, so the chosen step component is not remounted).
          const isLast = () => index() === lastIndex();
          const isStreaming = () => props.isStreaming;
          const size = () => props.size ?? "default";
          return renderTimelineItem(item, isLast, isStreaming, size);
        }}
      </For>
    </div>
  );
};
