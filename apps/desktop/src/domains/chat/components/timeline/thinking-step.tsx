import { TbOutlineBrain } from "solid-icons/tb";
import { type Component, createEffect, createMemo, createSignal, onCleanup } from "solid-js";
import { Markdown } from "~/domains/chat/components/markdown";
import { formatDuration } from "~/domains/chat/lib/format-duration";
import { CollapsibleStep } from "./collapsible-step";
import type { ThinkingMessagePart } from "./thinking-helpers";
import { TimelineStep } from "./timeline-step";

export interface ThinkingStepProps {
  isLast: boolean;
  isStreaming: boolean;
  part: ThinkingMessagePart;
}

const FOLLOW_THRESHOLD_PX = 24;

/**
 * A thinking part rendered as a timeline step. The brain icon pulses while
 * active. Auto-expand formula: `userToggled ?? (isStreaming && isLast)` —
 * expanded while streaming as the last step, collapsed otherwise, with manual
 * toggle overriding the auto behavior.
 */
export const ThinkingStep: Component<ThinkingStepProps> = (props) => {
  const isActive = createMemo(
    () =>
      props.part.startedAt !== undefined &&
      props.part.endedAt === undefined &&
      props.isStreaming === true,
  );
  const shouldFollow = createMemo(
    () => props.isStreaming === true && props.isLast && props.part.endedAt === undefined,
  );

  const label = createMemo(() => {
    if (isActive()) {
      return "Thinking...";
    }
    const { startedAt, endedAt } = props.part;
    if (startedAt !== undefined && endedAt !== undefined) {
      return `Thought for ${formatDuration(endedAt - startedAt)}`;
    }
    return "Thought";
  });

  const [userToggled, setUserToggled] = createSignal<boolean | null>(null);
  const expanded = createMemo(() => {
    if (userToggled() !== null) {
      return userToggled()!;
    }
    return props.isStreaming && props.isLast;
  });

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

  createEffect(
    () => shouldFollow(),
    (follow) => {
      if (follow) {
        userFollowing = true;
      }
    },
  );

  createEffect(
    () => scrollEl(),
    (el) => {
      if (!el) {
        return;
      }
      const handleScroll = (): void => {
        if (selfScrolling) {
          selfScrolling = false;
          if (el.scrollTop < lastProgrammaticTop - 2) {
            userFollowing = false;
          }
          return;
        }
        const distance = el.scrollHeight - el.scrollTop - el.clientHeight;
        userFollowing = distance < FOLLOW_THRESHOLD_PX;
      };
      el.addEventListener("scroll", handleScroll, { passive: true });
      return () => {
        el.removeEventListener("scroll", handleScroll);
      };
    },
  );

  createEffect(
    () => [scrollEl(), contentEl(), shouldFollow()] as const,
    ([el, content, follow]) => {
      if (!(el && content && follow) || typeof ResizeObserver === "undefined") {
        return;
      }
      const observer = new ResizeObserver(() => {
        scrollToBottom(el);
      });
      observer.observe(content);
      return () => {
        observer.disconnect();
      };
    },
  );

  createEffect(
    () => [scrollEl(), expanded(), shouldFollow(), props.part.text] as const,
    ([el, isExpanded, follow]) => {
      cancelPendingRaf();
      if (!(el && isExpanded && follow)) {
        return;
      }
      scrollToBottom(el);
      rafId = requestAnimationFrame(() => {
        rafId = null;
        scrollToBottom(el);
      });
    },
  );

  onCleanup(() => {
    cancelPendingRaf();
  });

  return (
    <TimelineStep icon={<TbOutlineBrain size={14} />} isLast={props.isLast}>
      <CollapsibleStep
        expanded={expanded()}
        label={<span>{label()}</span>}
        onToggle={() => setUserToggled(!expanded())}
      >
        <div
          class="max-h-[200px] overflow-y-auto py-1 italic leading-relaxed text-muted-foreground"
          data-slot="thinking-scroll"
          ref={setScrollEl}
        >
          <div ref={setContentEl}>
            <Markdown class="prose-p:m-0 text-sm" isStreaming={isActive()} text={props.part.text} />
          </div>
        </div>
      </CollapsibleStep>
    </TimelineStep>
  );
};
