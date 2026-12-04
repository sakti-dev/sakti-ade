import type { JSX } from "@solidjs/web";
import { TbOutlineChevronRight } from "solid-icons/tb";
import {
  type Accessor,
  createEffect,
  createMemo,
  createSignal,
  For,
  onCleanup,
  Show,
} from "solid-js";
import type { MessagePart, Turn, UIMessage } from "~/domains/chat/types";
import { activeSessionStore } from "~/domains/chat/stores/chat-store";
import { createLogger } from "~/shared/lib/logger";
import { formatDuration } from "~/domains/chat/lib/format-duration";
import { CHAT_COMPACT_STACK_GAP_CLASS, CHAT_STACK_GAP_CLASS } from "../layout";
import { Part, resolvePartStreaming } from "../parts/message-part";
import { PartFooter } from "../parts/part-footer";
import { flattenParts, getNonThinkingParts } from "./thinking-helpers";
import { TimelineRenderer } from "./timeline-renderer";

export interface SessionTurnProps {
  class?: string;
  /** Called when this turn's height changes (intermediates loaded/evicted). */
  onHeightChanged?: () => void;
  sessionId: string;
  turn: Accessor<Turn>;
}

function getUserText(turn: Turn): string {
  return turn.userMessage?.content ?? "";
}

function getPartCopyText(part: MessagePart): string | undefined {
  if (part.type === "text") {
    return part.text || undefined;
  }
  if (part.type === "thinking") {
    return part.text || undefined;
  }
  if (part.type === "tool_call") {
    return typeof part.result === "string" && part.result ? part.result : undefined;
  }
  return;
}

function MessageContent(msg: UIMessage, showFooter = false): JSX.Element {
  return (
    <div class={CHAT_COMPACT_STACK_GAP_CLASS}>
      <For each={getNonThinkingParts(msg.parts)}>
        {(part) => (
          <div class="flex flex-col gap-1">
            <Part isStreaming={resolvePartStreaming(part, msg.isStreaming)} part={part} />
            <Show when={showFooter && !part.isStreaming}>
              <PartFooter copyText={getPartCopyText(part)} timestamp={msg.timestamp} />
            </Show>
          </div>
        )}
      </For>
    </div>
  );
}

export function SessionTurn(props: SessionTurnProps): JSX.Element {
  const { actions } = activeSessionStore;
  const log = createLogger({ module: "SessionTurn" });
  const turn = props.turn;
  const [liveMs, setLiveMs] = createSignal(0);
  const [expanded, setExpanded] = createSignal(false);

  createEffect(
    () => [turn().startedAt, turn().endedAt] as const,
    ([startedAt, endedAt]) => {
      if (startedAt === null || endedAt !== null) {
        setLiveMs(0);
        return;
      }
      setLiveMs(Math.max(0, Date.now() - startedAt));
      const timer = setInterval(() => {
        setLiveMs(Math.max(0, Date.now() - startedAt));
      }, 1000);
      onCleanup(() => clearInterval(timer));
    },
  );

  // Auto-collapse ONLY when a streaming turn finishes (endedAt null → non-null).
  // defer: true so loaded history turns (endedAt always non-null) don't trigger.
  createEffect(
    () => turn().endedAt,
    (endedAt, prevEndedAt) => {
      if (endedAt !== null && prevEndedAt === null) {
        setExpanded(false);
        const tid = turn().turnId;
        if (tid) {
          actions.evictIntermediates(tid);
        }
      }
    },
    { defer: true },
  );

  const handleToggle = () => {
    const tid = turn().turnId;
    const wasExpanded = expanded();
    log.info("toggle clicked", {
      turnId: tid,
      wasExpanded,
      endedAt: turn().endedAt,
      msgCount: turn().intermediates.length + (turn().summary ? 1 : 0),
    });
    setExpanded(!wasExpanded);
    if (tid) {
      if (!wasExpanded) {
        void actions.loadIntermediates(tid, []);
      } else {
        actions.evictIntermediates(tid);
      }
    }
  };

  // Re-measure the virtual list when this turn's message count changes
  // (intermediates loaded on expand / evicted on collapse).
  createEffect(
    () => [turn().intermediates.length, turn().summary?.id] as const,
    () => {
      props.onHeightChanged?.();
    },
  );

  const durationLabel = createMemo(() => {
    const { startedAt, endedAt } = turn();
    if (startedAt === null) {
      return null;
    }
    if (endedAt !== null) {
      return formatDuration(endedAt - startedAt);
    }
    return formatDuration(liveMs());
  });

  const canCollapse = createMemo(() => {
    const t = turn();
    if (t.endedAt === null || t.error) {
      return false;
    }
    return t.intermediates.length > 0 || t.intermediateCount > 0 || Boolean(t.interrupted);
  });

  createEffect(
    () => [expanded(), canCollapse()] as const,
    (cur, prev) => {
      log.debug("header state", {
        expanded: cur[0],
        canCollapse: cur[1],
        prevExpanded: prev?.[0],
        prevCanCollapse: prev?.[1],
        endedAt: turn().endedAt,
        turnId: turn().turnId,
        msgCount: turn().intermediates.length + (turn().summary ? 1 : 0),
      });
    },
  );

  const intermediateMessages = createMemo(() => turn().intermediates);

  const summaryMessage = createMemo(() => turn().summary);

  const allMessages = createMemo(() => {
    const t = turn();
    return [...t.intermediates, ...(t.summary ? [t.summary] : [])];
  });

  // Flattened parts feed the TimelineRenderer. The individual part references
  // are preserved (spread does not clone), and streaming mutations happen
  // in-place at the store level, so the renderer's <For> keeps step nodes
  // mounted and Markdown does not replay its mount animation on each token.
  const allParts = createMemo(() => flattenParts(allMessages()));
  const intermediateParts = createMemo(() => flattenParts(intermediateMessages()));

  return (
    <div
      class={`${CHAT_STACK_GAP_CLASS} @container ${props.class ?? ""}`.trim()}
      data-component="session-turn"
      data-slot="session-turn-root"
    >
      <Show when={turn().userMessage}>
        <div class="flex flex-col items-end gap-1 px-3" data-slot="session-turn-user">
          <div class="@2xl:max-w-[450px] @4xl:max-w-[800px] max-w-[80%] rounded-2xl rounded-br-none bg-primary px-4 py-2 text-primary-foreground text-sm">
            <div class="mb-1 font-medium text-primary-foreground/70 text-xs">You</div>
            {getUserText(turn())}
          </div>
          <PartFooter
            copyText={getUserText(turn()) || undefined}
            timestamp={turn().userMessage?.timestamp ?? Date.now()}
          />
        </div>
      </Show>

      <Show when={durationLabel() && (turn().endedAt === null || canCollapse())}>
        <button
          class="flex w-full items-center gap-2 border-border/50 border-b px-3 py-1.5 text-left text-muted-foreground text-xs transition-colors hover:bg-muted/30 disabled:cursor-default disabled:hover:bg-transparent"
          data-slot="turn-header"
          disabled={!canCollapse()}
          onClick={handleToggle}
          type="button"
        >
          <Show when={canCollapse()}>
            <span class={`inline-flex transition-transform ${expanded() ? "rotate-90" : ""}`}><TbOutlineChevronRight size={14} /></span>
          </Show>
          <Show when={turn().endedAt === null}>
            <div class="h-3 w-3 animate-spin rounded-full border-2 border-current border-t-transparent" />
          </Show>
          <span>
            {turn().endedAt === null
              ? "Working for "
              : turn().interrupted
                ? "Interrupted after "
                : "Worked for "}
            {durationLabel()}
          </span>
        </button>
      </Show>

      {/*
        Non-collapsible turn (streaming, or finished with no intermediates):
        show the timeline. Text parts render prominent inside the timeline, so
        the final answer reads as the main content, not a muted footnote. A
        footer timestamp is shown once the turn has finished.
      */}
      <Show when={!canCollapse() && (turn().summary || turn().intermediates.length > 0)}>
        <div class="px-3 [overflow-anchor:none]" data-slot="session-turn-stream">
          <Show when={turn().error && !turn().working}>
            <div class="mb-3 rounded-lg bg-destructive/10 p-3 text-destructive text-sm">
              {turn().error}
            </div>
          </Show>
          <TimelineRenderer isStreaming={turn().endedAt === null} parts={allParts()} />
          <Show when={turn().endedAt !== null && summaryMessage()}>
            {(summary) => (
              <PartFooter
                copyText={summary().content || undefined}
                timestamp={summary().timestamp}
              />
            )}
          </Show>
        </div>
      </Show>

      {/* Collapsible: intermediate timeline + always-visible summary */}
      <Show when={canCollapse()}>
        <div
          class="grid transition-[grid-template-rows] duration-200 ease-in-out"
          style={{
            "grid-template-rows": expanded() ? "1fr" : "0fr",
          }}
        >
          <div class="min-h-0 overflow-hidden">
            <Show when={expanded()}>
              <div class="px-3 py-2 opacity-50 [overflow-anchor:none]">
                <TimelineRenderer isStreaming={false} parts={intermediateParts()} />
              </div>
            </Show>
          </div>
        </div>

        <Show when={summaryMessage()}>
          {(msg) => (
            <div
              class="flex flex-col gap-3 px-3 [overflow-anchor:none]"
              data-slot="session-turn-stream"
            >
              {MessageContent(msg(), true)}
            </div>
          )}
        </Show>
      </Show>
    </div>
  );
}
