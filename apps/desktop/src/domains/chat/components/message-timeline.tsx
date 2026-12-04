import {
  type Accessor,
  type Component,
  createEffect,
  createMemo,
  createSignal,
  For,
  onCleanup,
  Show,
} from "solid-js";
import type { VirtualListItem } from "../lib/create-virtual-list";
import { createVirtualList } from "../lib/create-virtual-list";
import type { Turn } from "../types";
import { Markdown } from "./markdown";

export interface MessageTimelineProps {
  class?: string;
  estimateSize?: (turn: Turn, containerWidth: number) => number;
  sessionId: string;
  turns: Accessor<Turn[]>;
}

const DEFAULT_ESTIMATED_TURN_HEIGHT = 120;

export const MessageTimeline: Component<MessageTimelineProps> = (props) => {
  const [containerWidth, setContainerWidth] = createSignal(0);

  const virtual = createVirtualList<Turn>({
    follow: { threshold: 150 },
    estimateSize: (turn) =>
      props.estimateSize ? props.estimateSize(turn, containerWidth()) : DEFAULT_ESTIMATED_TURN_HEIGHT,
    getItemKey: (turn) => turn.id,
    items: props.turns,
    overscan: 4,
  });

  // Derive stable key strings + a lookup map from the virtual list state.
  // <For> compares items by reference — strings are primitives (=== by value),
  // so items with the same key survive state recomputes without DOM recreation.
  const visibleKeys = createMemo(() => virtual.state().items.map((i) => i.key));
  const itemByKey = createMemo(() => {
    const map = new Map<string, VirtualListItem>();
    for (const item of virtual.state().items) {
      map.set(item.key, item);
    }
    return map;
  });

  createEffect(
    () => virtual.scrollElement(),
    (el) => {
      if (!el) {
        return;
      }

      const updateWidth = () => setContainerWidth(el.clientWidth);
      updateWidth();

      if (typeof ResizeObserver !== "undefined") {
        const widthObserver = new ResizeObserver(updateWidth);
        widthObserver.observe(el);
        onCleanup(() => widthObserver.disconnect());
      }

      if (props.turns().length > 0) {
        virtual.scrollToBottom();
      }

      if (typeof document !== "undefined" && document.fonts) {
        document.fonts.ready
          .then(() => {
            virtual.bumpMeasure();
          })
          .catch(() => {});
      }
    },
  );

  return (
    <div
      aria-label="Chat"
      aria-live="polite"
      class={`flex-1 overflow-y-auto ${props.class ?? ""}`.trim()}
      ref={virtual.setScrollElement}
      role="log"
    >
      <Show
        fallback={
          <div class="p-4 text-center text-muted-foreground text-sm">
            No messages yet. Start a conversation!
          </div>
        }
        when={props.turns().length > 0}
      >
        <div
          style={{
            height: `${virtual.state().totalHeight}px`,
            position: "relative",
            width: "100%",
          }}
        >
          <For each={visibleKeys()}>
            {(key) => {
              const item = () => itemByKey().get(key);
              let unobserve: (() => void) | undefined;
              onCleanup(() => unobserve?.());
              return (
                <div
                  ref={(el: HTMLDivElement) => {
                    unobserve?.();
                    const i = item();
                    if (i) {
                      unobserve = virtual.observeItem(el, i.index);
                    }
                  }}
                  style={{
                    left: 0,
                    "padding-bottom": "20px",
                    position: "absolute",
                    top: 0,
                    transform: `translateY(${item()?.start ?? 0}px)`,
                    width: "100%",
                  }}
                >
                  <Show when={item()}>
                    {(i) => (
                      <Show when={props.turns()[i().index]}>
                        {(turn) => (
                          <div class="space-y-3" data-turn-id={turn().id}>
                            <Show when={turn().userMessage}>
                              {(userMsg) => (
                                <div class="rounded-lg bg-zinc-800/60 px-3 py-2 text-sm text-zinc-100">
                                  {userMsg().content}
                                </div>
                              )}
                            </Show>
                            <Show when={turn().summary}>
                              {(summary) => (
                                <Markdown
                                  isStreaming={summary().isStreaming}
                                  text={summary().content}
                                />
                              )}
                            </Show>
                          </div>
                        )}
                      </Show>
                    )}
                  </Show>
                </div>
              );
            }}
          </For>
        </div>
      </Show>
    </div>
  );
}
