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
import { type Component, createMemo, createSignal, For, Show } from "solid-js";

import { openFileTab } from "~/domains/tabs/stores/tabs-store";
import { cn } from "~/shared/lib/cn";

import type { ToolCallPart } from "./shared";
import { ExploreSubagentCard } from "./explore-subagent-card";
import {
  buildToolLineView,
  isExploreSubagentTool,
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
  if (isExploreSubagentTool(props.part.toolName)) {
    return (
      <ExploreSubagentCard
        class={props.class}
        part={props.part}
        showIcon={props.showIcon}
      />
    );
  }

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
          <Show when={view().diffStats}>
            {(stats) => (
              <span
                class="flex items-center gap-1 font-mono text-[11px]"
                data-testid="tool-diff-stats"
              >
                <span class="text-emerald-400">+{stats().additions}</span>
                <span class="text-red-400">-{stats().deletions}</span>
              </span>
            )}
          </Show>
          <Show when={view().exitCode !== undefined}>
            <span
              class={cn(
                "rounded border px-1.5 py-0.5 font-mono text-[10.5px]",
                view().exitCode === 0
                  ? "border-emerald-500/25 bg-emerald-500/10 text-emerald-400"
                  : "border-destructive/30 bg-destructive/10 text-destructive"
              )}
              data-slot="summary-muted"
            >
              exit {view().exitCode}
            </span>
          </Show>
          <Show when={view().mcpInfo}>
            {(mcp) => (
              <span
                class="border-border bg-muted/60 text-muted-foreground rounded border px-1.5 py-0.5 font-mono text-[10.5px]"
                data-testid="tool-mcp-server"
              >
                {mcp().server}
              </span>
            )}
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
                <Show
                  fallback={
                    <>
                      <Show when={view().fullCommand}>
                        {(cmd) => (
                          <div class="border-border bg-muted/30 overflow-hidden rounded-md border">
                            <div class="border-border bg-muted/40 text-muted-foreground flex items-center justify-between gap-2 border-b px-2.5 py-1 font-mono text-[11px]">
                              <span class="min-w-0 truncate">$ {cmd()}</span>
                            </div>
                            <Show when={outputText()}>
                              {(out) => (
                                <pre
                                  class={cn(
                                    "max-h-64 overflow-auto p-2 font-mono text-xs break-words whitespace-pre-wrap",
                                    view().failed
                                      ? "text-destructive"
                                      : "text-foreground"
                                  )}
                                >
                                  {out()}
                                </pre>
                              )}
                            </Show>
                          </div>
                        )}
                      </Show>
                      <Show when={!view().fullCommand && view().mcpInfo}>
                        {(mcp) => (
                          <div
                            class="border-border bg-muted/30 overflow-hidden rounded-md border"
                            data-testid="tool-mcp-body"
                          >
                            <div class="border-border bg-muted/40 text-muted-foreground flex items-center justify-between gap-2 border-b px-2.5 py-1 font-mono text-[11px]">
                              <span>External MCP · {mcp().server}</span>
                              <span>{mcp().tool}</span>
                            </div>
                            <Show when={mcp().args.length > 0}>
                              <div class="grid grid-cols-[88px_minmax(0,1fr)] gap-x-2.5 gap-y-1 p-2 text-[11.5px]">
                                <For each={mcp().args}>
                                  {(arg) => (
                                    <>
                                      <span class="text-muted-foreground truncate font-mono text-[11px]">
                                        {arg.key}
                                      </span>
                                      <span class="text-foreground break-words">
                                        {arg.value}
                                      </span>
                                    </>
                                  )}
                                </For>
                              </div>
                            </Show>
                            <Show when={outputText()}>
                              {(out) => (
                                <pre
                                  class={cn(
                                    "border-border max-h-64 overflow-auto border-t p-2 font-mono text-xs break-words whitespace-pre-wrap",
                                    view().failed
                                      ? "text-destructive"
                                      : "text-muted-foreground"
                                  )}
                                >
                                  {out()}
                                </pre>
                              )}
                            </Show>
                          </div>
                        )}
                      </Show>
                      <Show
                        when={
                          !view().fullCommand &&
                          !view().mcpInfo &&
                          view().category === "read" &&
                          view().readLines
                        }
                      >
                        <div
                          class="border-border bg-muted/30 overflow-hidden rounded-md border"
                          data-testid="tool-read-body"
                        >
                          <Show when={view().filePath}>
                            {(path) => (
                              <div class="border-border bg-muted/40 text-muted-foreground flex items-center justify-between gap-2 border-b px-2.5 py-1 font-mono text-[11px]">
                                <span class="min-w-0 truncate">{path()}</span>
                                <button
                                  class="border-border bg-secondary text-foreground hover:bg-accent shrink-0 cursor-pointer rounded border px-1.5 py-0.5 font-sans text-[10.5px]"
                                  onClick={() => openFileTab(path())}
                                  type="button"
                                >
                                  Open
                                </button>
                              </div>
                            )}
                          </Show>
                          <div class="max-h-64 overflow-auto py-1 font-mono text-[11.5px] leading-relaxed">
                            <For each={view().readLines ?? []}>
                              {(line) => (
                                <div class="grid grid-cols-[38px_minmax(0,1fr)] px-2">
                                  <span class="text-muted-foreground/50 pr-2.5 text-right tabular-nums select-none">
                                    {line.lineNumber}
                                  </span>
                                  <span class="text-foreground whitespace-pre">
                                    {line.text}
                                  </span>
                                </div>
                              )}
                            </For>
                          </div>
                        </div>
                      </Show>
                      <Show
                        when={
                          !view().fullCommand &&
                          !view().mcpInfo &&
                          view().category === "search" &&
                          view().searchGroups
                        }
                      >
                        <div
                          class="border-border bg-muted/30 overflow-hidden rounded-md border"
                          data-testid="tool-search-body"
                        >
                          <div class="border-border bg-muted/40 text-muted-foreground flex items-center justify-between gap-2 border-b px-2.5 py-1 font-mono text-[11px]">
                            <span class="min-w-0 truncate">
                              {view().target || "Search results"}
                            </span>
                            <span>
                              {(view().searchGroups ?? []).length} files
                            </span>
                          </div>
                          <div class="max-h-64 space-y-1.5 overflow-auto p-2 text-[11.5px]">
                            <For each={view().searchGroups ?? []}>
                              {(group) => (
                                <div class="space-y-0.5">
                                  <button
                                    class="text-foreground hover:text-primary cursor-pointer font-mono text-[11px] font-medium"
                                    onClick={() => openFileTab(group.file)}
                                    type="button"
                                  >
                                    {group.file}
                                  </button>
                                  <For each={group.matches}>
                                    {(m) => (
                                      <div class="text-muted-foreground truncate pl-2 font-mono text-[11px]">
                                        <Show when={m.line}>
                                          {(ln) => (
                                            <span class="text-muted-foreground/60 mr-1.5">
                                              L{ln()}
                                            </span>
                                          )}
                                        </Show>
                                        {m.text}
                                      </div>
                                    )}
                                  </For>
                                </div>
                              )}
                            </For>
                          </div>
                        </div>
                      </Show>
                      <Show
                        when={
                          !view().fullCommand &&
                          !view().mcpInfo &&
                          !(view().category === "read" && view().readLines) &&
                          !(
                            view().category === "search" && view().searchGroups
                          )
                        }
                      >
                        <Show when={view().detailInput}>
                          {(raw) => (
                            <pre class="border-border bg-muted/40 text-muted-foreground max-h-48 overflow-auto rounded-md border p-2 font-mono text-xs break-words whitespace-pre-wrap">
                              {raw()}
                            </pre>
                          )}
                        </Show>
                        <Show when={outputText()}>
                          {(out) => (
                            <pre
                              class={cn(
                                "border-border bg-muted/40 max-h-64 overflow-auto rounded-md border p-2 font-mono text-xs break-words whitespace-pre-wrap",
                                view().failed
                                  ? "text-destructive"
                                  : "text-foreground"
                              )}
                            >
                              {out()}
                            </pre>
                          )}
                        </Show>
                      </Show>
                      <Show when={isOutputClipped()}>
                        <button
                          class="text-muted-foreground hover:text-foreground text-xs underline"
                          onClick={() => setShowFullOutput(true)}
                          type="button"
                        >
                          Show full output
                        </button>
                      </Show>
                    </>
                  }
                  when={
                    view().category === "fileChange" &&
                    view().diffLines !== null
                  }
                >
                  <div
                    class="border-border bg-muted/30 overflow-hidden rounded-md border"
                    data-testid="tool-diff-body"
                  >
                    <Show when={view().filePath}>
                      {(path) => (
                        <div class="border-border bg-muted/40 text-muted-foreground flex items-center justify-between gap-2 border-b px-2.5 py-1 font-mono text-[11px]">
                          <span class="min-w-0 truncate">{path()}</span>
                          <button
                            class="border-border bg-secondary text-foreground hover:bg-accent shrink-0 cursor-pointer rounded border px-1.5 py-0.5 font-sans text-[10.5px]"
                            onClick={() =>
                              openFileTab(path(), { diffMode: true })
                            }
                            type="button"
                          >
                            Open diff
                          </button>
                        </div>
                      )}
                    </Show>
                    <div class="max-h-64 overflow-auto font-mono text-[11.5px] leading-relaxed">
                      <For each={view().diffLines ?? []}>
                        {(line) => (
                          <div
                            class={cn(
                              "grid grid-cols-[24px_minmax(0,1fr)] px-2",
                              line.kind === "add" &&
                                "bg-emerald-500/10 text-emerald-200",
                              line.kind === "del" && "bg-red-500/10 text-red-200",
                              line.kind === "ctx" && "text-muted-foreground"
                            )}
                          >
                            <span class="text-muted-foreground/60 select-none">
                              {line.kind === "add"
                                ? "+"
                                : line.kind === "del"
                                  ? "-"
                                  : " "}
                            </span>
                            <span class="break-words whitespace-pre-wrap">
                              {line.text}
                            </span>
                          </div>
                        )}
                      </For>
                    </div>
                  </div>
                </Show>
              </div>
            </Show>
          </div>
        </div>
      </Show>
    </div>
  );
};
