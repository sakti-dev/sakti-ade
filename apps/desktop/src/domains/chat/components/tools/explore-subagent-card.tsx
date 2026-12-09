import { TbOutlineChevronRight, TbOutlineRobot } from "solid-icons/tb";
import {
  type Component,
  createEffect,
  createMemo,
  createSignal,
  onCleanup,
  Show,
} from "solid-js";

import { formatDuration } from "~/domains/chat/lib/format-duration";
import { exploreStreamFor } from "~/domains/chat/stores/chat-store";
import type { MessagePart } from "~/domains/chat/types";
import { cn } from "~/shared/lib/cn";

import { TimelineRenderer } from "../timeline/timeline-renderer";
import type { ToolCallPart } from "./shared";

const FOLLOW_THRESHOLD_PX = 24;

const dirBasename = (dirPath: string): string => {
  const trimmed = dirPath.replace(/\/+$/, "");
  if (trimmed === "" || trimmed === "/") {
    return trimmed || "/";
  }
  const idx = trimmed.lastIndexOf("/");
  return idx >= 0 ? trimmed.slice(idx + 1) : trimmed;
};

const parseExploreResult = (
  raw: unknown
): { summary?: string; targetCwd?: string; codedbActive?: boolean; durationMs?: number } => {
  if (typeof raw !== "string" || raw.trim().length === 0) {
    return {};
  }
  try {
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    return {
      ...(typeof parsed.summary === "string" ? { summary: parsed.summary } : {}),
      ...(typeof parsed.targetCwd === "string" ? { targetCwd: parsed.targetCwd } : {}),
      ...(typeof parsed.codedbActive === "boolean"
        ? { codedbActive: parsed.codedbActive }
        : {}),
      ...(typeof parsed.durationMs === "number" ? { durationMs: parsed.durationMs } : {}),
    };
  } catch {
    return { summary: raw };
  }
};

export interface ExploreSubagentCardProps {
  class?: string;
  part: ToolCallPart;
  showIcon?: boolean;
}

/**
 * Inline `explore` subagent card rendered inside `ToolLine`.
 * Auto-expands while running, renders nested `MessagePart[]` via
 * `<TimelineRenderer size="compact" />` in a `max-h-[200px]` scroll box with
 * `ThinkingStep`-style `userFollowing` auto-scroll, and auto-collapses once done.
 */
export const ExploreSubagentCard: Component<ExploreSubagentCardProps> = (props) => {
  const args = createMemo<Record<string, unknown>>(() => {
    const raw = props.part.input;
    return raw !== null && typeof raw === "object" && !Array.isArray(raw)
      ? (raw as Record<string, unknown>)
      : {};
  });
  const task = createMemo(() => {
    const raw = args().task;
    return typeof raw === "string" && raw.trim().length > 0
      ? raw.trim()
      : "Exploring codebase";
  });
  const requestedCwd = createMemo(() => {
    const raw = args().cwd;
    return typeof raw === "string" && raw.trim().length > 0 ? raw.trim() : undefined;
  });

  const stream = createMemo(() => exploreStreamFor(props.part.toolCallId, task()));
  const parsedResult = createMemo(() => parseExploreResult(props.part.result));

  const isRunning = createMemo(() => {
    if (props.part.status === "done" || props.part.status === "error") {
      return false;
    }
    return props.part.status === "running" || stream()?.status === "running";
  });
  const failed = createMemo(
    () => props.part.status === "error" || stream()?.status === "error"
  );

  const [userToggled, setUserToggled] = createSignal<boolean | null>(null);
  const expanded = createMemo(() => {
    const manual = userToggled();
    if (manual !== null) {
      return manual;
    }
    return isRunning();
  });

  const targetCwd = createMemo(
    () => stream()?.targetCwd ?? parsedResult().targetCwd ?? requestedCwd()
  );
  const cwdLabel = createMemo(() => {
    const cwd = targetCwd();
    if (cwd === undefined) {
      return undefined;
    }
    if (cwd.startsWith("/tmp/")) {
      return cwd;
    }
    return dirBasename(cwd);
  });
  const codedbActive = createMemo(
    () => stream()?.codedbActive ?? parsedResult().codedbActive ?? false
  );
  const durationLabel = createMemo(() => {
    const ms = stream()?.durationMs ?? parsedResult().durationMs;
    return ms !== undefined && ms >= 0 ? formatDuration(ms) : undefined;
  });

  const displayParts = createMemo<MessagePart[]>(() => {
    const liveParts = stream()?.parts ?? [];
    if (liveParts.length > 0) {
      return liveParts;
    }
    const summary = stream()?.summary ?? parsedResult().summary;
    if (summary !== undefined && summary.trim().length > 0) {
      return [{ text: summary, type: "text" }];
    }
    return [];
  });

  // ThinkingStep-style auto-follow scroll inside max-h-[200px] body
  const [scrollEl, setScrollEl] = createSignal<HTMLDivElement | undefined>(undefined);
  const [contentEl, setContentEl] = createSignal<HTMLDivElement | undefined>(undefined);
  let userFollowing = true;
  let selfScrolling = false;
  let lastProgrammaticTop = 0;
  let rafId: number | null = null;

  const cancelPendingRaf = (): void => {
    if (rafId !== null) {
      cancelAnimationFrame(rafId);
      rafId = null;
    }
  };

  const scrollToBottom = (el: HTMLElement): void => {
    if (!userFollowing) {
      return;
    }
    const maxTop = Math.max(0, el.scrollHeight - el.clientHeight);
    if (el.scrollTop === maxTop) {
      return;
    }
    selfScrolling = true;
    const previousTop = el.scrollTop;
    el.scrollTop = el.scrollHeight;
    lastProgrammaticTop = el.scrollTop;
    if (el.scrollTop === previousTop) {
      selfScrolling = false;
    }
  };

  createEffect(isRunning, (running) => {
    if (running) {
      userFollowing = true;
    }
  });

  createEffect(scrollEl, (el) => {
    if (!el) {
      return;
    }
    const handleScroll = (): void => {
      if (selfScrolling) {
        selfScrolling = false;
        if (el.scrollTop === lastProgrammaticTop) {
          return;
        }
      }
      const distanceFromBottom = el.scrollHeight - (el.scrollTop + el.clientHeight);
      userFollowing = distanceFromBottom <= FOLLOW_THRESHOLD_PX;
    };
    el.addEventListener("scroll", handleScroll, { passive: true });
    onCleanup(() => {
      el.removeEventListener("scroll", handleScroll);
    });
  });

  createEffect(
    () => [scrollEl(), expanded(), isRunning(), displayParts()] as const,
    ([el, isExpanded, running]) => {
      cancelPendingRaf();
      if (!(el && isExpanded && running)) {
        return;
      }
      scrollToBottom(el);
      rafId = requestAnimationFrame(() => {
        rafId = null;
        scrollToBottom(el);
      });
    }
  );

  createEffect(
    () => [contentEl(), expanded(), isRunning()] as const,
    ([inner, isExpanded, running]) => {
      if (!(inner && isExpanded && running) || typeof ResizeObserver === "undefined") {
        return;
      }
      const observer = new ResizeObserver(() => {
        const el = scrollEl();
        if (el) {
          scrollToBottom(el);
        }
      });
      observer.observe(inner);
      onCleanup(() => observer.disconnect());
    }
  );

  onCleanup(() => {
    cancelPendingRaf();
  });

  const hasBody = createMemo(() => isRunning() || displayParts().length > 0);

  return (
    <div class="w-full min-w-0" data-testid="explore-subagent-card">
      <button
        aria-expanded={hasBody() ? (expanded() ? "true" : "false") : undefined}
        class={cn(
          "group/tool-line flex w-full items-center gap-2 py-1.5 text-left text-sm focus-visible:outline-none",
          hasBody() ? "cursor-pointer" : "cursor-default",
          failed() && "text-destructive",
          props.class
        )}
        data-component="tool-summary-row"
        data-status={props.part.status}
        onClick={() => {
          if (hasBody()) {
            setUserToggled(!expanded());
          }
        }}
        type="button"
      >
        <Show when={props.showIcon !== false}>
          <span
            class={cn(
              "flex size-4 shrink-0 items-center justify-center",
              isRunning() ? "text-primary animate-pulse" : "text-muted-foreground"
            )}
          >
            <TbOutlineRobot size={14} />
          </span>
        </Show>

        <span class="text-muted-foreground group-hover/tool-line:text-foreground shrink-0 transition-colors">
          {isRunning() ? "Exploring" : failed() ? "Explore failed" : "Explored"}
        </span>

        <span
          class="text-foreground min-w-0 truncate font-medium"
          data-slot="summary-main"
          title={task()}
        >
          {task()}
        </span>

        <span class="ml-auto flex shrink-0 items-center gap-1.5 pl-2">
          <Show when={cwdLabel()}>
            {(cwd) => (
              <span
                class="border-border bg-muted/60 text-muted-foreground max-w-[140px] truncate rounded border px-1.5 py-0.5 font-mono text-[10.5px]"
                data-testid="explore-cwd-pill"
              >
                {cwd()}
              </span>
            )}
          </Show>
          <Show when={codedbActive()}>
            <span
              class="border-primary/30 bg-primary/10 text-primary rounded border px-1.5 py-0.5 font-mono text-[10px]"
              data-testid="explore-codedb-pill"
            >
              codedb
            </span>
          </Show>
          <Show when={isRunning()}>
            <span class="bg-primary inline-block h-1.5 w-1.5 animate-pulse rounded-full" />
          </Show>
          <Show when={durationLabel()}>
            {(dur) => (
              <span class="text-muted-foreground text-[11px] tabular-nums">
                {dur()}
              </span>
            )}
          </Show>
          <Show when={hasBody()}>
            <span
              class={cn(
                "text-muted-foreground inline-flex transition-transform duration-150",
                expanded() && "rotate-90"
              )}
            >
              <TbOutlineChevronRight size={14} />
            </span>
          </Show>
        </span>
      </button>

      <Show when={hasBody() && expanded()}>
        <div
          class={cn(
            "mb-2 ml-2 overflow-hidden rounded-lg border bg-muted/25",
            isRunning() ? "border-primary/30" : "border-border"
          )}
          data-testid="explore-subagent-body"
        >
          <Show when={stream()?.harnessLabel || cwdLabel()}>
            <div class="border-border bg-muted/35 text-muted-foreground flex items-center justify-between gap-2 border-b px-2.5 py-1 text-[11px]">
              <span class="truncate">
                {stream()?.harnessLabel ?? "Explore"}
                {stream()?.modelLabel ? ` · ${stream()!.modelLabel}` : ""}
              </span>
              <Show when={cwdLabel()}>
                {(cwd) => (
                  <span class="text-muted-foreground/80 truncate font-mono text-[10.5px]">
                    read-only · {cwd()}
                  </span>
                )}
              </Show>
            </div>
          </Show>
          <div
            class="max-h-[200px] overflow-y-auto px-2.5 py-2"
            data-slot="explore-scroll"
            ref={setScrollEl}
          >
            <div ref={setContentEl}>
              <Show
                fallback={
                  <div class="text-muted-foreground flex items-center gap-2 py-1 text-xs">
                    <span class="bg-primary/80 inline-block h-1.5 w-1.5 animate-pulse rounded-full" />
                    <span>Starting explore subagent…</span>
                  </div>
                }
                when={displayParts().length > 0}
              >
                <TimelineRenderer
                  isStreaming={isRunning()}
                  parts={displayParts()}
                  size="compact"
                />
              </Show>
            </div>
          </div>
        </div>
      </Show>
    </div>
  );
};
