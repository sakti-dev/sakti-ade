import type { JSX } from "@solidjs/web";
import { FiEye, FiFolder, FiGlobe, FiSearch, FiTerminal } from "solid-icons/fi";
import {
  TbOutlineBrain,
  TbOutlineChevronRight,
  TbOutlineListCheck,
  TbOutlinePencil,
  TbOutlinePlug,
  TbOutlineRobot,
  TbOutlineTool,
} from "solid-icons/tb";
import { type Component, createMemo, createSignal, Show } from "solid-js";

import { cn } from "~/shared/lib/cn";

import type { ToolCallPart } from "./shared";
import {
  buildToolLineView,
  type ToolIconName,
  truncateOutputDetail,
} from "./tool-line-model";

const GLYPH_MAP: Record<ToolIconName, () => JSX.Element> = {
  bot: () => <TbOutlineRobot size={14} />,
  brain: () => <TbOutlineBrain size={14} />,
  eye: () => <FiEye size={14} />,
  folder: () => <FiFolder size={14} />,
  globe: () => <FiGlobe size={14} />,
  "list-checks": () => <TbOutlineListCheck size={14} />,
  pencil: () => <TbOutlinePencil size={14} />,
  plug: () => <TbOutlinePlug size={14} />,
  search: () => <FiSearch size={14} />,
  "square-terminal": () => <FiTerminal size={14} />,
  wrench: () => <TbOutlineTool size={14} />,
};

export const ToolGlyph: Component<{
  class?: string;
  iconName: ToolIconName;
}> = (props) => (
  <span
    class={cn("flex size-4 shrink-0 items-center justify-center", props.class)}
  >
    {GLYPH_MAP[props.iconName]()}
  </span>
);

export const ToolPartIcon: Component<{ class?: string; part: ToolCallPart }> = (
  props
) => {
  const view = createMemo(() => buildToolLineView(props.part));
  return (
    <ToolGlyph
      class={cn(
        view().failed ? "text-destructive/70" : "text-muted-foreground",
        props.class
      )}
      iconName={view().iconName}
    />
  );
};

export interface ToolLineProps {
  class?: string;
  part: ToolCallPart;
  /** Hide leading icon when rendered inside a parent TimelineStep that owns the icon column. */
  showIcon?: boolean;
}

export const ToolLine: Component<ToolLineProps> = (props) => {
  const [expanded, setExpanded] = createSignal(false);
  const [showFullOutput, setShowFullOutput] = createSignal(false);
  const view = createMemo(() => buildToolLineView(props.part));

  const outputText = createMemo(() => {
    const out = view().output;
    if (!out) {
      return null;
    }
    return showFullOutput() ? out : truncateOutputDetail(out);
  });

  const isOutputClipped = createMemo(() => {
    const out = view().output;
    return Boolean(
      out && !showFullOutput() && truncateOutputDetail(out) !== out
    );
  });

  return (
    <div class="w-full min-w-0">
      <button
        aria-expanded={
          view().hasDetail ? (expanded() ? "true" : "false") : undefined
        }
        class={cn(
          "group/tool-line flex w-full items-center gap-2 py-1.5 text-left text-sm focus-visible:outline-none",
          view().hasDetail ? "cursor-pointer" : "cursor-default",
          view().failed && "text-destructive",
          props.class
        )}
        data-component="tool-summary-row"
        data-status={view().status}
        onClick={() => {
          if (view().hasDetail) {
            setExpanded((prev) => !prev);
          }
        }}
        type="button"
      >
        <Show when={props.showIcon !== false}>
          <ToolGlyph
            class={
              view().failed ? "text-destructive/70" : "text-muted-foreground"
            }
            iconName={view().iconName}
          />
        </Show>

        <Show when={view().verb}>
          {(verb) => (
            <span class="text-muted-foreground group-hover/tool-line:text-foreground shrink-0 transition-colors">
              {verb()}
            </span>
          )}
        </Show>

        <Show when={view().target}>
          <span
            class="text-foreground group-hover/tool-line:text-foreground min-w-0 truncate transition-colors"
            data-slot="summary-main"
            title={view().titleAttr}
          >
            {view().target}
          </span>
        </Show>

        <span class="ml-auto flex shrink-0 items-center gap-1.5 pl-2">
          <Show when={view().exitCode !== undefined && view().exitCode !== 0}>
            <span class="text-destructive text-xs" data-slot="summary-muted">
              exit {view().exitCode}
            </span>
          </Show>
          <Show when={view().hasDetail}>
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

      <Show when={view().hasDetail}>
        <div
          class="grid transition-[grid-template-rows] duration-200 ease-in-out"
          style={{ "grid-template-rows": expanded() ? "1fr" : "0fr" }}
        >
          <div class="min-h-0 overflow-hidden">
            <Show when={expanded()}>
              <div class="space-y-1.5 pb-2 pl-2">
                <Show when={view().fullCommand}>
                  {(cmd) => (
                    <pre class="border-border bg-muted/40 text-foreground max-h-48 overflow-auto rounded-md border p-2 font-mono text-xs break-words whitespace-pre-wrap">
                      {cmd()}
                    </pre>
                  )}
                </Show>
                <Show when={view().detailInput}>
                  {(raw) => (
                    <pre class="border-border bg-muted/40 text-muted-foreground max-h-48 overflow-auto rounded-md border p-2 font-mono text-xs break-words whitespace-pre-wrap">
                      {raw()}
                    </pre>
                  )}
                </Show>
                <Show when={outputText()}>
                  {(out) => (
                    <div class="space-y-1">
                      <pre
                        class={cn(
                          "border-border bg-muted/40 max-h-64 overflow-auto rounded-md border p-2 font-mono text-xs break-words whitespace-pre-wrap",
                          view().failed ? "text-destructive" : "text-foreground"
                        )}
                      >
                        {out()}
                      </pre>
                      <Show when={isOutputClipped()}>
                        <button
                          class="text-muted-foreground hover:text-foreground text-xs underline"
                          onClick={() => setShowFullOutput(true)}
                          type="button"
                        >
                          Show full output
                        </button>
                      </Show>
                    </div>
                  )}
                </Show>
              </div>
            </Show>
          </div>
        </div>
      </Show>
    </div>
  );
};
