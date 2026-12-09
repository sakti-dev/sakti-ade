import { FiCheck, FiExternalLink, FiX } from "solid-icons/fi";
import { type Component, Show } from "solid-js";

import type { MessagePart } from "~/domains/chat/types";
import { openPlanSpecTab } from "~/domains/tabs/stores/tabs-store";
import { cn } from "~/shared/lib/cn";

import type { PartProps } from "./part-registry";

type NoticePartData = Extract<MessagePart, { type: "notice" }>;

const TONE_TEXT_CLASS: Record<NoticePartData["tone"], string> = {
  error: "text-red-400/90",
  info: "text-muted-foreground/85",
  warning: "text-amber-400/90",
};

const specButtonLabel = (
  kind: NonNullable<NoticePartData["gate"]>["kind"],
  specTab: "Proposal.md" | "Spec"
): string => {
  if (specTab === "Proposal.md") {
    return "Open Proposal";
  }
  return kind === "onboarding" ? "Open Summary" : "Open Spec";
};

/**
 * Durable timeline divider (e.g. a `/compact` result) or settled gate
 * checkpoint (e.g. `Approved to Build`, `Merged to main`).
 */
export const NoticePart: Component<PartProps> = (props) => {
  const notice = (): NoticePartData | undefined =>
    props.part.type === "notice" ? props.part : undefined;

  return (
    <Show when={notice()}>
      {(data) => (
        <Show
          fallback={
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
          }
          when={data().gate}
        >
          {(gate) => {
            const dismissed = () => gate().outcome === "dismissed";
            return (
              <div
                aria-label={data().label}
                class="border-border bg-card my-1 flex items-center gap-2 rounded-lg border px-3 py-2 text-xs"
                data-component="settled-gate-part"
                data-testid="timeline-settled-gate"
              >
                <span
                  aria-hidden="true"
                  class={cn(
                    "inline-flex h-[18px] w-[18px] shrink-0 items-center justify-center rounded-full",
                    dismissed()
                      ? "bg-secondary text-muted-foreground"
                      : "bg-success/15 text-success"
                  )}
                >
                  {dismissed() ? <FiX size={11} /> : <FiCheck size={11} />}
                </span>
                <span class="text-foreground font-semibold">
                  {data().label}
                </span>
                <Show when={data().detail}>
                  {(detail) => (
                    <span class="text-muted-foreground truncate text-[11.5px]">
                      · {detail()}
                    </span>
                  )}
                </Show>
                <Show when={gate().specTab}>
                  {(specTab) => (
                    <button
                      class="border-border text-muted-foreground hover:bg-accent hover:text-foreground ml-auto inline-flex shrink-0 cursor-pointer items-center gap-1 rounded border px-2 py-0.5 text-[11px] font-medium transition-colors"
                      onClick={() => openPlanSpecTab(specTab())}
                      type="button"
                    >
                      {specButtonLabel(gate().kind, specTab())}
                      <FiExternalLink aria-hidden="true" size={10} />
                    </button>
                  )}
                </Show>
              </div>
            );
          }}
        </Show>
      )}
    </Show>
  );
};
