import { type Component, Show } from "solid-js";

import type { MessagePart } from "~/domains/chat/types";

import type { PartProps } from "./part-registry";

type NoticePartData = Extract<MessagePart, { type: "notice" }>;

const TONE_TEXT_CLASS: Record<NoticePartData["tone"], string> = {
  error: "text-red-400/90",
  info: "text-muted-foreground/85",
  warning: "text-amber-400/90",
};

/**
 * Durable timeline divider (e.g. a `/compact` result): a subtle centered
 * label between two hairlines, never a chat bubble.
 */
export const NoticePart: Component<PartProps> = (props) => {
  const notice = (): NoticePartData | undefined =>
    props.part.type === "notice" ? props.part : undefined;

  return (
    <Show when={notice()}>
      {(data) => (
        <div
          aria-label={data().label}
          class="flex items-center gap-3 py-2"
          data-component="notice-part"
          data-testid="timeline-notice"
          role="separator"
        >
          <span aria-hidden="true" class="bg-border/60 h-px flex-1" />
          <span
            class={`shrink-0 text-center text-[11px] font-medium tracking-wide ${TONE_TEXT_CLASS[data().tone]}`}
          >
            {data().label}
            <Show when={data().detail}>
              {(detail) => (
                <span class="text-muted-foreground/60 ml-1.5 font-normal">
                  {detail()}
                </span>
              )}
            </Show>
          </span>
          <span aria-hidden="true" class="bg-border/60 h-px flex-1" />
        </div>
      )}
    </Show>
  );
};
