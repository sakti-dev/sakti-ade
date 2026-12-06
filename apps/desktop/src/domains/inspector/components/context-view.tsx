import type {
  WorkspaceContextDto,
  WorkspaceContextItemDto,
  WorkspaceHistoryItemDto,
  WorkspaceHistoryRole,
} from "@sakti-code/server";
import { createEffect, createMemo, createSignal, For, Show } from "solid-js";

import { workspaceUsage } from "~/domains/chat/stores/chat-store";
import { openFileTab } from "~/domains/tabs/stores/tabs-store";
import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import { cn } from "~/shared/lib/cn";

import {
  contextError,
  contextLoading,
  refreshWorkspaceContext,
  workspaceContext,
} from "../stores/inspector-store";

/**
 * **Context** (**Standard Memory**): the live ACP token window, every
 * discovered workspace instruction/capability, and canonical SQLite history.
 * ACP only reports a total `used`/`size`, so the segmented bar is labelled as
 * an estimate derived from discovered character counts.
 */

const ITEM_TONES: Record<WorkspaceContextItemDto["kind"], string> = {
  acp_command: "text-[#818cf8]",
  command: "text-[#38bdf8]",
  instruction: "text-[#818cf8]",
  project_config: "text-[#f59e0b]",
  role_brief: "text-[#c084fc]",
  rule: "text-[#f472b6]",
  skill: "text-[#22c55e]",
};

const ROLE_TONES: Record<WorkspaceHistoryRole, string> = {
  assistant: "text-[#22c55e]",
  notice: "text-[#f59e0b]",
  tool: "text-[#f59e0b]",
  user: "text-[#60a5fa]",
};

const SEGMENT_COLORS = ["#6366f1", "#3b82f6", "#22c55e"] as const;

/** Compact token counts: `842`, `18.4k`, `400k`. */
const formatCount = (value: number): string =>
  value >= 1000
    ? `${Number((value / 1000).toFixed(1))}k`
    : `${Math.round(value)}`;

const formatChars = (value: number): string => `${formatCount(value)} chars`;

const percentOf = (tokens: number, size: number | null): number =>
  size === null || size <= 0
    ? 0
    : Math.max(0, Math.min(100, (tokens / size) * 100));

const TokenCard = (props: { breakdown: WorkspaceContextDto | null }) => {
  const liveUsage = () => workspaceUsage();
  const used = () => liveUsage()?.used ?? props.breakdown?.usage.used ?? null;
  const size = () => liveUsage()?.size ?? props.breakdown?.usage.size ?? null;

  const readout = (): string => {
    const usedValue = used();
    const sizeValue = size();
    if (usedValue === null && sizeValue === null) {
      return "No usage reported yet";
    }
    const usedText = usedValue === null ? "—" : formatCount(usedValue);
    const sizeText = sizeValue === null ? "—" : formatCount(sizeValue);
    return `${usedText} / ${sizeText}`;
  };
  /** `null` until ACP reports both halves of the window. */
  const percentUsed = (): string | null => {
    const usedValue = used();
    const sizeValue = size();
    if (usedValue === null || sizeValue === null || sizeValue <= 0) {
      return null;
    }
    return `${((usedValue / sizeValue) * 100).toFixed(1)}% used`;
  };
  const segments = () => props.breakdown?.usage.segments ?? [];

  return (
    <div class="border-border bg-background rounded-lg border p-3">
      <div class="text-muted-foreground text-[11px] font-semibold">
        Standard Memory
      </div>
      <div class="mt-1.5 flex items-baseline justify-between gap-2">
        <span class="text-foreground text-xs font-semibold">
          {percentUsed() ?? "—"}
        </span>
        <span class="text-muted-foreground font-mono text-[10px]">
          {readout()}
        </span>
      </div>
      <div
        aria-label="Estimated context breakdown"
        class="bg-secondary mt-1.5 flex h-1.5 w-full overflow-hidden rounded-full"
        role="img"
      >
        <For each={segments()}>
          {(segment, index) => (
            <div
              class="h-full"
              style={{
                "background-color":
                  SEGMENT_COLORS[index()] ?? SEGMENT_COLORS[0],
                width: `${percentOf(segment.tokens, size())}%`,
              }}
            />
          )}
        </For>
      </div>
      <Show when={segments().length > 0}>
        <div class="mt-1.5 flex flex-wrap items-center gap-x-2 gap-y-1">
          <For each={segments()}>
            {(segment, index) => (
              <span class="text-muted-foreground flex items-center gap-1 font-mono text-[10px]">
                <span
                  class="inline-block h-1.5 w-1.5 rounded-full"
                  style={{
                    "background-color":
                      SEGMENT_COLORS[index()] ?? SEGMENT_COLORS[0],
                  }}
                />
                {segment.label} {formatCount(segment.tokens)}
              </span>
            )}
          </For>
          <span class="text-muted-foreground/70 text-[10px] italic">
            estimated breakdown
          </span>
        </div>
      </Show>
    </div>
  );
};

const AccordionHeader = (props: {
  readonly expanded: boolean;
  readonly label: string;
  readonly meta: string;
  readonly onToggle: () => void;
  readonly tone: string;
}) => (
  <button
    aria-expanded={props.expanded ? "true" : "false"}
    class="hover:bg-secondary w-full cursor-pointer px-2 py-1.5 text-left transition-colors"
    onClick={props.onToggle}
    type="button"
  >
    <div class="flex items-center justify-between gap-2">
      <span class={cn("text-[10px] font-semibold tracking-wider", props.tone)}>
        {props.label}
      </span>
      <span class="text-muted-foreground font-mono text-[10px]">
        {props.meta} {props.expanded ? "⌄" : "›"}
      </span>
    </div>
  </button>
);

const SystemItem = (props: { readonly item: WorkspaceContextItemDto }) => {
  const [open, setOpen] = createSignal(false);

  return (
    <div class="border-border bg-background rounded-md border">
      <button
        aria-expanded={open() ? "true" : "false"}
        class="hover:bg-secondary w-full cursor-pointer px-2 py-1.5 text-left transition-colors"
        onClick={() => setOpen((prev) => !prev)}
        type="button"
      >
        <div class="flex items-center justify-between gap-2">
          <span
            class={cn(
              "truncate text-[10px] font-semibold tracking-wider",
              ITEM_TONES[props.item.kind]
            )}
          >
            {props.item.label}
          </span>
          <span class="text-muted-foreground shrink-0 font-mono text-[10px]">
            {formatChars(props.item.chars)} {open() ? "⌄" : "›"}
          </span>
        </div>
        <div class="text-muted-foreground mt-0.5 truncate text-[11px]">
          {props.item.detail ?? props.item.path ?? props.item.kind}
        </div>
      </button>
      <Show when={open()}>
        <div class="border-border border-t px-2 py-1.5">
          <pre class="text-muted-foreground overflow-x-auto font-mono text-[10px] leading-4 whitespace-pre-wrap">
            {props.item.preview.length === 0
              ? "(no preview available)"
              : props.item.preview}
          </pre>
          <div class="mt-1.5 flex items-center justify-between gap-2">
            <span class="text-muted-foreground/70 text-[10px]">
              {props.item.truncated ? "preview truncated" : "full body"}
            </span>
            <Show when={props.item.path}>
              {(path) => (
                <button
                  aria-label={`Open ${props.item.label}`}
                  class="border-border text-foreground hover:bg-secondary cursor-pointer rounded-sm border px-1.5 py-0.5 text-[10px] font-medium transition-colors"
                  onClick={() => openFileTab(path())}
                  type="button"
                >
                  Open
                </button>
              )}
            </Show>
          </div>
        </div>
      </Show>
    </div>
  );
};

const HistoryItem = (props: { readonly item: WorkspaceHistoryItemDto }) => {
  const [open, setOpen] = createSignal(false);

  return (
    <div class="border-border bg-background rounded-md border">
      <AccordionHeader
        expanded={open()}
        label={props.item.label}
        meta={formatChars(props.item.chars)}
        onToggle={() => setOpen((prev) => !prev)}
        tone={ROLE_TONES[props.item.role]}
      />
      <Show when={!open()}>
        <div class="text-muted-foreground mt-0.5 truncate px-2 pb-1.5 text-[11px]">
          {props.item.preview}
        </div>
      </Show>
      <Show when={open()}>
        <div class="border-border border-t px-2 py-1.5">
          <pre class="text-muted-foreground overflow-x-auto font-mono text-[10px] leading-4 whitespace-pre-wrap">
            {props.item.payload}
          </pre>
          <div class="text-muted-foreground/70 mt-1 text-[10px]">
            {props.item.status} · turn {props.item.turnSeq} ·{" "}
            {props.item.payloadKind}
          </div>
        </div>
      </Show>
    </div>
  );
};

const SectionHeading = (props: {
  readonly label: string;
  readonly meta: string;
}) => (
  <div class="mt-3 flex items-baseline justify-between">
    <span class="text-muted-foreground text-[11px] font-medium tracking-wider uppercase">
      {props.label}
    </span>
    <span class="text-muted-foreground/70 font-mono text-[10px]">
      {props.meta}
    </span>
  </div>
);

const SystemSection = (props: { readonly context: WorkspaceContextDto }) => (
  <>
    <SectionHeading
      label="System"
      meta={`${props.context.system.length} items · ${formatChars(
        props.context.systemChars
      )}`}
    />
    <div class="mt-1.5 space-y-1.5">
      <For each={props.context.system}>
        {(item) => <SystemItem item={item} />}
      </For>
      <Show when={props.context.system.length === 0}>
        <p class="text-muted-foreground text-xs">
          No instructions discovered in this workspace.
        </p>
      </Show>
    </div>
  </>
);

const HistorySection = (props: { readonly context: WorkspaceContextDto }) => (
  <>
    <SectionHeading
      label="History"
      meta={`${props.context.history.length} entries · ${formatChars(
        props.context.historyChars
      )}`}
    />
    <div class="mt-1.5 space-y-1.5">
      <For each={props.context.history}>
        {(item) => <HistoryItem item={item} />}
      </For>
      <Show when={props.context.history.length === 0}>
        <p class="text-muted-foreground text-xs">
          No turns yet. History is read from SQLite, not placeholders.
        </p>
      </Show>
    </div>
  </>
);

const ContextBody = (props: {
  readonly context: WorkspaceContextDto | null;
}) => (
  <Show
    fallback={
      <Show
        fallback={
          <p class="text-muted-foreground mt-3 text-xs">
            {contextLoading() ? "Reading workspace context…" : "No workspace."}
          </p>
        }
        when={contextError()}
      >
        {(error) => <p class="text-muted-foreground mt-3 text-xs">{error()}</p>}
      </Show>
    }
    when={props.context}
  >
    {(context) => (
      <>
        <SystemSection context={context()} />
        <HistorySection context={context()} />
      </>
    )}
  </Show>
);

const ContextView = () => {
  // Re-read whenever the workspace changes; `turn.end` / `workspace.usage`
  // arrive through `connectContextRefresh`.
  createEffect(
    () => activeContextKey(),
    (workspaceId) => {
      void refreshWorkspaceContext(workspaceId);
    }
  );

  const context = createMemo<WorkspaceContextDto | null>(() => {
    const dto = workspaceContext();
    return dto !== null && dto.workspaceId === activeContextKey() ? dto : null;
  });

  return (
    <section aria-label="Context">
      <div aria-label="Standard Memory">
        <TokenCard breakdown={context()} />
        <ContextBody context={context()} />
      </div>
    </section>
  );
};

export { ContextView };
