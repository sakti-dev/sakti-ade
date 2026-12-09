import type { JSX } from "@solidjs/web";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  onCleanup,
  Show,
} from "solid-js";
import type { Accessor, Component } from "solid-js";

import type { TurnSlice } from "~/domains/chat/components/timeline/session-turn";
import {
  MissionActions,
  missionActionsVisible,
  pendingGateAnchor,
} from "~/domains/workspace/components/mission-actions";

import type { VirtualListItem } from "../lib/create-virtual-list";
import { createVirtualList } from "../lib/create-virtual-list";
import type { Turn } from "../types";
import { SessionTurn } from "./timeline/session-turn";

export interface MessageTimelineProps {
  class?: string;
  estimateSize?: (turn: Turn, containerWidth: number) => number;
  /** Extra content rendered after the last turn (e.g. the Orchestrator DAG). */
  footer?: JSX.Element;
  sessionId: string;
  turns: Accessor<Turn[]>;
}

const DEFAULT_ESTIMATED_TURN_HEIGHT = 120;
const ESTIMATED_MISSION_ACTIONS_HEIGHT = 160;
const ESTIMATED_FOOTER_HEIGHT = 240;
const MISSION_ACTIONS_ROW_ID = "mission-actions";
const FOOTER_ROW_ID = "timeline-footer";

type TimelineRow =
  | { id: string; kind: "turn"; slice?: TurnSlice; turn: Turn }
  | { id: string; kind: "mission-actions" }
  | { id: string; kind: "footer" };

const isGateToolCall = (toolName: string, suffix: string): boolean =>
  toolName === suffix || toolName.endsWith(`.${suffix}`);

/** Index of the intermediate holding the tool call that staged the gate, -1 if absent. */
const findGateToolCallIndex = (turn: Turn, suffix: string): number => {
  for (const [index, message] of turn.intermediates.entries()) {
    const hasCall = message.parts.some(
      (part) =>
        part.type === "tool_call" && isGateToolCall(part.toolName, suffix)
    );
    if (hasCall) {
      return index;
    }
  }
  return -1;
};

export const MessageTimeline: Component<MessageTimelineProps> = (props) => {
  const [containerWidth, setContainerWidth] = createSignal(0);

  // Rows are the virtual list's unit: whole turns, gate-split turn slices,
  // the MissionActions card, and the footer all get their own measured slot.
  const rows = createMemo<TimelineRow[]>(() => {
    const turns = props.turns();
    const anchor = pendingGateAnchor();
    const gateToolName =
      anchor !== null && anchor.workspaceId === props.sessionId
        ? anchor.toolName
        : null;
    const list: TimelineRow[] = [];
    let anchoredCard = false;

    for (const turn of turns) {
      if (gateToolName !== null && !anchoredCard) {
        const gateIdx = findGateToolCallIndex(turn, gateToolName);
        if (gateIdx !== -1) {
          anchoredCard = true;
          list.push(
            {
              id: `${turn.id}#a`,
              kind: "turn",
              slice: {
                intermediates: turn.intermediates.slice(0, gateIdx + 1),
                showError: false,
                showSummary: false,
                showUserMessage: true,
              },
              turn,
            },
            { id: MISSION_ACTIONS_ROW_ID, kind: "mission-actions" }
          );
          const tail = turn.intermediates.slice(gateIdx + 1);
          if (tail.length > 0 || turn.summary !== null) {
            list.push({
              id: `${turn.id}#b`,
              kind: "turn",
              slice: {
                intermediates: tail,
                showError: true,
                showSummary: true,
                showUserMessage: false,
              },
              turn,
            });
          }
          continue;
        }
      }
      list.push({ id: turn.id, kind: "turn", turn });
    }

    if (missionActionsVisible() && !anchoredCard) {
      list.push({ id: MISSION_ACTIONS_ROW_ID, kind: "mission-actions" });
    }
    if (props.footer !== undefined) {
      list.push({ id: FOOTER_ROW_ID, kind: "footer" });
    }
    return list;
  });

  const virtual = createVirtualList<TimelineRow>({
    estimateSize: (row) => {
      if (row.kind === "turn") {
        return props.estimateSize
          ? props.estimateSize(row.turn, containerWidth())
          : DEFAULT_ESTIMATED_TURN_HEIGHT;
      }
      return row.kind === "mission-actions"
        ? ESTIMATED_MISSION_ACTIONS_HEIGHT
        : ESTIMATED_FOOTER_HEIGHT;
    },
    follow: { threshold: 150 },
    getItemKey: (row) => row.id,
    items: rows,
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
  const rowByKey = createMemo(() => {
    const map = new Map<string, TimelineRow>();
    for (const row of rows()) {
      map.set(row.id, row);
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

      let widthObserver: ResizeObserver | undefined;
      if (typeof ResizeObserver !== "undefined") {
        widthObserver = new ResizeObserver(updateWidth);
        widthObserver.observe(el);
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

      return () => widthObserver?.disconnect();
    }
  );

  const turnRow = (key: string) => {
    const row = rowByKey().get(key);
    return row?.kind === "turn" ? row : null;
  };

  const NonTurnRow = (p: {
    readonly footer: JSX.Element | undefined;
    readonly rowKey: string;
  }) => {
    const kind = () => rowByKey().get(p.rowKey)?.kind;
    return (
      <Show when={kind() === "footer"} fallback={<MissionActions />}>
        {p.footer}
      </Show>
    );
  };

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
          <div class="text-muted-foreground p-4 text-center text-sm">
            No messages yet. Start a conversation!
          </div>
        }
        when={
          props.turns().length > 0 ||
          rows().some((row) => row.kind === "mission-actions")
        }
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
                  data-row-id={key}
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
                  <Show
                    when={turnRow(key)}
                    fallback={<NonTurnRow footer={props.footer} rowKey={key} />}
                  >
                    {(row) => (
                      <div data-turn-id={key}>
                        <SessionTurn
                          onHeightChanged={virtual.bumpMeasure}
                          sessionId={props.sessionId}
                          slice={row().slice}
                          turn={() => row().turn}
                        />
                      </div>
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
};
