import { type Component, Show } from "solid-js";

import { cn } from "~/shared/lib/cn";

import type { ToolCallPart } from "../tools/shared";
import { ToolLine } from "../tools/tool-line";
import type { PartProps } from "./part-registry";

export const ToolPart: Component<PartProps> = (props) => {
  const toolCallPart = (): ToolCallPart | undefined => {
    if (props.part.type !== "tool_call") return undefined;
    return props.part;
  };

  return (
    <Show when={toolCallPart()}>
      {(tc) => (
        <div class={cn("tool-part-wrapper")} data-component="tool-part-wrapper">
          <ToolLine part={tc()} showIcon />
        </div>
      )}
    </Show>
  );
};
