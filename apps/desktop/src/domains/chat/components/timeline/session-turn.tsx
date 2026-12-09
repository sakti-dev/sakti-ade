import type { HarnessStartupPhase } from "@sakti-code/server";
import type { JSX } from "@solidjs/web";
import { TbOutlineChevronRight } from "solid-icons/tb";
import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import type { Accessor } from "solid-js";

import { formatDuration } from "~/domains/chat/lib/format-duration";
import { stripSystemProgressUpdate } from "~/domains/chat/lib/strip-progress-update";
import {
  activeSessionStore,
  workspaceHarnessPhase,
} from "~/domains/chat/stores/chat-store";
import type { MessagePart, Turn, UIMessage } from "~/domains/chat/types";
import { createLogger } from "~/shared/lib/logger";
import { WorkingIndicator } from "~/shared/ui/working-indicator";

import { CHAT_COMPACT_STACK_GAP_CLASS, CHAT_STACK_GAP_CLASS } from "../layout";
import { Part, resolvePartStreaming } from "../parts/message-part";
import { PartFooter } from "../parts/part-footer";
import { flattenParts, getNonThinkingParts } from "./thinking-helpers";
import { TimelineRenderer } from "./timeline-renderer";

const HARNESS_DISPLAY_NAMES: Record<string, string> = {
  antigravity: "Antigravity",
  "vibe-acp": "Mistral Vibe",
};

const formatHarnessStartupLabel = (
  harnessId: string,
  phase: HarnessStartupPhase
): string => {
  const name = HARNESS_DISPLAY_NAMES[harnessId] ?? harnessId;
  switch (phase) {
    case "mcp": {
      return `Starting ${name} MCP servers`;
    }
    case "resume": {
      return `Resuming ${name} session`;
    }
    case "connecting": {
      return `Connecting to ${name}`;
    }
    case "starting":
    default: {
      return `Starting ${name}`;
    }
  }
};

/**
 * A partial view of a turn, produced when the timeline splits a turn around an
 * anchored gate card: pre-gate content (slice A) renders above the card,
 * post-gate content (slice B) renders below it as a continuation turn.
 */
export interface TurnSlice {
  /** Intermediates this slice renders (already filtered by the timeline). */
  readonly intermediates: readonly UIMessage[];
  /** Whether the turn's summary (final assistant response) renders here. */
  readonly showSummary: boolean;
  /** Whether the turn's error banner renders here. */
  readonly showError: boolean;
  /** Whether the turn's user message renders here. */
  readonly showUserMessage: boolean;
}

export interface SessionTurnProps {
  class?: string;
  /** Called when this turn's height changes (intermediates loaded/evicted). */
  onHeightChanged?: () => void;
  sessionId: string;
  /**
   * Render only a slice of the turn. Slices render their timeline directly —
   * never collapsed — because the collapse affordance belongs to whole turns.
   */
  slice?: TurnSlice;
  turn: Accessor<Turn>;
}

function getUserText(message: UIMessage | null): string {
  return stripSystemProgressUpdate(message?.content ?? "");
}

function getPartCopyText(part: MessagePart): string | undefined {
  if (part.type === "text") {
    return part.text || undefined;
  }
  if (part.type === "thinking") {
    return part.text || undefined;
  }
  if (part.type === "tool_call") {
    return typeof part.result === "string" && part.result
      ? part.result
      : undefined;
  }
  return;
}

function MessageContent(msg: UIMessage, showFooter = false): JSX.Element {
  return (
    <div class={CHAT_COMPACT_STACK_GAP_CLASS}>
      <For each={getNonThinkingParts(msg.parts)}>
        {(part) => (
          <div class="flex flex-col gap-1">
            <Part
              isStreaming={resolvePartStreaming(part, msg.isStreaming)}
              part={part}
            />
            <Show when={showFooter && !part.isStreaming}>
              <PartFooter
                copyText={getPartCopyText(part)}
                timestamp={msg.timestamp}
              />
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
  const { turn } = props;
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
      return () => clearInterval(timer);
    }
  );

  // Auto-collapse ONLY when a streaming turn finishes (endedAt null → non-null).
  // defer: true so loaded history turns (endedAt always non-null) don't trigger.
  createEffect(
    () => turn().endedAt,
    (endedAt, prevEndedAt) => {
      if (endedAt !== null && prevEndedAt === null) {
        setExpanded(false);
      }
    },
    { defer: true }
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
  };

  // Re-measure the virtual list when this turn's message count changes
  // (intermediates loaded on expand / evicted on collapse).
  createEffect(
    () => [turn().intermediates.length, turn().summary?.id] as const,
    () => {
      props.onHeightChanged?.();
    }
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
    if (props.slice !== undefined) {
      return false;
    }
    const t = turn();
    if (t.endedAt === null || t.error) {
      return false;
    }
    return (
      t.intermediates.length > 0 ||
      t.intermediateCount > 0 ||
      Boolean(t.interrupted)
    );
  });

  createEffect(
    () => {
      const t = turn();
      return {
        canCollapse: canCollapse(),
        endedAt: t.endedAt,
        expanded: expanded(),
        hasDurationHeader: Boolean(
          t.startedAt !== null && (t.endedAt === null || canCollapse())
        ),
        msgCount: t.intermediates.length + (t.summary ? 1 : 0),
        startedAt: t.startedAt,
        turnId: t.turnId,
        working: t.working,
      };
    },
    (cur, prev) => {
      if (cur.endedAt === null || prev?.endedAt === null) {
        log.debug("live_turn_header", cur);
      } else {
        log.debug("header state", {
          ...cur,
          prevCanCollapse: prev?.canCollapse,
          prevExpanded: prev?.expanded,
        });
      }
    }
  );

  const intermediateMessages = createMemo(() =>
    props.slice ? props.slice.intermediates : turn().intermediates
  );

  const summaryMessage = createMemo(() => {
    if (props.slice !== undefined && !props.slice.showSummary) {
      return null;
    }
    return turn().summary;
  });

  const userMessageView = createMemo(() => {
    if (props.slice !== undefined && !props.slice.showUserMessage) {
      return null;
    }
    return turn().userMessage;
  });

  const errorView = () => {
    if (props.slice !== undefined && !props.slice.showError) {
      return null;
    }
    return turn().error;
  };

  const allMessages = createMemo(() => {
    const summary = summaryMessage();
    return [...intermediateMessages(), ...(summary ? [summary] : [])];
  });

  // Flattened parts feed the TimelineRenderer. The individual part references
  // are preserved (spread does not clone), and streaming mutations happen
  // in-place at the store level, so the renderer's <For> keeps step nodes
  // mounted and Markdown does not replay its mount animation on each token.
  const allParts = createMemo(() => flattenParts(allMessages()));
  const intermediateParts = createMemo(() =>
    flattenParts(intermediateMessages())
  );

  return (
    <div
      class={`${CHAT_STACK_GAP_CLASS} @container ${props.class ?? ""}`.trim()}
      data-component="session-turn"
      data-slot="session-turn-root"
    >
      <Show when={userMessageView()}>
        {(userMsg) => (
          <div
            class="flex flex-col items-end gap-1 px-3"
            data-slot="session-turn-user"
          >
            <div class="bg-primary text-primary-foreground max-w-[80%] rounded-2xl rounded-br-none px-4 py-2 text-sm @2xl:max-w-[450px] @4xl:max-w-[800px]">
              <div class="text-primary-foreground/70 mb-1 text-xs font-medium">
                You
              </div>
              <div class="break-words whitespace-pre-wrap">
                {getUserText(userMsg())}
              </div>
            </div>
            <PartFooter
              copyText={getUserText(userMsg()) || undefined}
              timestamp={userMsg().timestamp ?? Date.now()}
            />
          </div>
        )}
      </Show>

      <Show
        when={
          durationLabel() &&
          (props.slice !== undefined ||
            turn().endedAt === null ||
            canCollapse())
        }
      >
        <button
          class="border-border/50 text-muted-foreground hover:bg-muted/30 flex w-full items-center gap-2 border-b px-3 py-1.5 text-left text-xs transition-colors disabled:cursor-default disabled:hover:bg-transparent"
          data-slot="turn-header"
          disabled={!canCollapse()}
          onClick={handleToggle}
          type="button"
        >
          <Show when={canCollapse()}>
            <span
              class={`inline-flex transition-transform ${expanded() ? "rotate-90" : ""}`}
            >
              <TbOutlineChevronRight size={14} />
            </span>
          </Show>
          <Show when={turn().endedAt === null}>
            <WorkingIndicator />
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

      <Show
        when={
          turn().endedAt === null &&
          !summaryMessage() &&
          intermediateMessages().length === 0 &&
          !turn().error
        }
      >
        {(() => {
          const startup = () => workspaceHarnessPhase()[props.sessionId];
          const label = () => {
            const entry = startup();
            return entry === undefined
              ? "Thinking"
              : formatHarnessStartupLabel(entry.harnessId, entry.phase);
          };
          return (
            <div
              class="text-muted-foreground flex items-center gap-2 px-3 py-1.5 text-xs"
              data-testid="harness-starting-row"
            >
              <span class="bg-primary/80 inline-block h-1.5 w-1.5 animate-pulse rounded-full" />
              <span class="animate-pulse">{label()}</span>
            </div>
          );
        })()}
      </Show>

      {/*
        Non-collapsible turn (streaming, or finished with no intermediates):
        show the timeline. Text parts render prominent inside the timeline, so
        the final answer reads as the main content, not a muted footnote. A
        footer timestamp is shown once the turn has finished.
      */}
      <Show
        when={
          !canCollapse() &&
          (summaryMessage() || intermediateMessages().length > 0 || errorView())
        }
      >
        <div
          class="px-3 [overflow-anchor:none]"
          data-slot="session-turn-stream"
        >
          <Show when={errorView() && !turn().working}>
            <div class="bg-destructive/10 text-destructive mb-3 rounded-lg p-3 text-sm">
              {errorView()}
            </div>
          </Show>
          <TimelineRenderer
            isStreaming={turn().endedAt === null}
            parts={allParts()}
          />
          <Show
            when={(() => {
              if (turn().endedAt === null) {
                return null;
              }
              const summary = summaryMessage();
              if (!summary || summary.parts.every((p) => p.type === "notice")) {
                return null;
              }
              return summary;
            })()}
          >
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
                <TimelineRenderer
                  isStreaming={false}
                  parts={intermediateParts()}
                />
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
