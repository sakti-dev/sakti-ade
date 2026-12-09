import type { MessagePart } from "~/domains/chat/types";

import {
  isExploreToolCategory,
  isHiddenLifecycleTool,
} from "../tools/tool-line-model";

export type ToolCallPart = Extract<MessagePart, { type: "tool_call" }>;

function isExplorePart(part: MessagePart): boolean {
  return part.type === "tool_call" && isExploreToolCategory(part);
}

export type TimelineItem =
  | { kind: "single"; part: MessagePart }
  | { kind: "explore"; parts: ToolCallPart[] };

/**
 * Group consecutive explore tools (read, grep, find) into a single "explore"
 * item when 2+ appear in a row. Other parts break the run and become "single"
 * items. Exact part references are preserved (no cloning).
 */
export function groupTimelineParts(parts: MessagePart[]): TimelineItem[] {
  const visibleParts = parts.filter(
    (part) =>
      part.type !== "tool_call" || !isHiddenLifecycleTool(part.toolName)
  );
  const items: TimelineItem[] = [];
  let i = 0;

  while (i < visibleParts.length) {
    if (isExplorePart(visibleParts[i]!)) {
      const group: ToolCallPart[] = [];
      while (i < visibleParts.length && isExplorePart(visibleParts[i]!)) {
        group.push(visibleParts[i] as ToolCallPart);
        i++;
      }
      if (group.length >= 2) {
        items.push({ kind: "explore", parts: group });
      } else {
        items.push({ kind: "single", part: group[0]! });
      }
    } else {
      items.push({ kind: "single", part: visibleParts[i]! });
      i++;
    }
  }

  return items;
}
