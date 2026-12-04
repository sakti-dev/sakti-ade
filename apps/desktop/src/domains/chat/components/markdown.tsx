import type { Component } from "solid-js";
import { Show } from "solid-js";
import { Velomark } from "@velomark/core";

export interface MarkdownProps {
  class?: string;
  isStreaming?: boolean;
  text: string;
}

export const Markdown: Component<MarkdownProps> = (props) => {
  return (
    <div
      class={`velomark-markdown max-w-none text-[0.95rem] ${props.class ?? ""}`.trim()}
      data-component="markdown"
    >
      <Show when={props.text}>
        <Velomark
          animated={
            props.isStreaming
              ? {
                  maxStaggerWindow: 800,
                }
              : false
          }
          caret={props.isStreaming ? "block" : undefined}
          markdown={props.text}
          remend={{}}
        />
      </Show>
    </div>
  );
};
