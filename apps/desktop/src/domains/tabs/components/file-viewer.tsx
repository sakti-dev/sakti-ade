import type { FileContentDto, FileDiffDto } from "@sakti-code/server";
import { createEffect, createMemo, createSignal, For, Show } from "solid-js";

import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import { cn } from "~/shared/lib/cn";
import { openInEditor } from "~/shared/lib/desktop-bridge";
import {
  fetchWorkspaceFileContent,
  fetchWorkspaceFileDiff,
} from "~/shared/lib/server-api";
import { Segmented } from "~/shared/ui/segmented";

import { parseUnifiedDiff } from "../lib/parse-unified-diff";
import type { FileTabRequest, FileTabView } from "../stores/tabs-store";

/**
 * Read-only File tab: line-numbered code with **File / Diff** switching and an
 * **Open in External Editor** action. Everything it needs is
 * `path` + a reveal request, so a future Monaco-backed renderer can replace
 * the body without touching the tab store or the server routes.
 */

/** Guard against DOM blowups on very large (but still textual) files. */
const MAX_RENDERED_LINES = 4000;

export interface FileViewerProps {
  /** Workspace-relative path shown in the tab. */
  readonly path: string;
  /** Live latest reveal request recorded by `openFileTab`. */
  readonly request?: () => FileTabRequest | undefined;
}

const CodeLines = (props: {
  readonly content: string;
  readonly highlightLine?: number;
}) => {
  const lines = createMemo(() => {
    const all = props.content.split("\n");
    // A trailing newline yields one empty trailing element: drop it.
    const trimmed =
      all.length > 0 && all.at(-1) === "" ? all.slice(0, -1) : all;
    return trimmed.slice(0, MAX_RENDERED_LINES);
  });

  let scroller: HTMLDivElement | undefined;
  createEffect(
    () => props.highlightLine,
    (line) => {
      if (line === undefined) {
        return;
      }
      const target = scroller?.querySelector(`[data-line="${line}"]`);
      target?.scrollIntoView?.({ block: "center" });
    }
  );

  return (
    <div
      class="h-full overflow-auto font-mono text-[12px] leading-[1.55]"
      data-component="file-code"
      ref={scroller}
    >
      <For each={lines()}>
        {(text, index) => {
          const lineNumber = () => index() + 1;
          const highlighted = () => props.highlightLine === lineNumber();
          return (
            <div
              class={cn("flex min-w-full", highlighted() && "bg-warning/10")}
              data-highlighted={highlighted() ? "true" : "false"}
              data-line={lineNumber()}
            >
              <span class="text-muted-foreground/60 w-12 shrink-0 pr-3 text-right tabular-nums select-none">
                {lineNumber()}
              </span>
              <span class="text-foreground pr-4 whitespace-pre">{text}</span>
            </div>
          );
        }}
      </For>
    </div>
  );
};

const DiffLines = (props: { readonly unified: string }) => {
  const lines = createMemo(() =>
    parseUnifiedDiff(props.unified).slice(0, MAX_RENDERED_LINES)
  );

  return (
    <div
      class="h-full overflow-auto font-mono text-[12px] leading-[1.55]"
      data-component="file-diff"
    >
      <For each={lines()}>
        {(line) => (
          <div
            class={cn(
              "pr-4 whitespace-pre",
              line.kind === "add" && "bg-success/10 text-success",
              line.kind === "remove" && "bg-destructive/10 text-destructive",
              line.kind === "hunk" &&
                "text-muted-foreground/70 bg-secondary/40",
              line.kind === "meta" && "text-muted-foreground/50",
              line.kind === "context" && "text-muted-foreground"
            )}
            data-kind={line.kind}
          >
            {line.kind === "add"
              ? `+${line.text}`
              : line.kind === "remove"
                ? `-${line.text}`
                : line.kind === "context"
                  ? ` ${line.text}`
                  : line.text}
          </div>
        )}
      </For>
    </div>
  );
};

const VIEW_OPTIONS = [
  { label: "File", value: "file" },
  { label: "Diff", value: "diff" },
] as const;

const EmptyNotice = (props: { readonly label: string }) => (
  <div class="flex h-full items-center justify-center">
    <p class="text-muted-foreground text-xs">{props.label}</p>
  </div>
);

const ContentBody = (props: {
  readonly content: FileContentDto | null;
  readonly highlightLine?: number;
}) => (
  <Show fallback={<EmptyNotice label="Loading file…" />} when={props.content}>
    {(content) => (
      <Show
        fallback={
          <EmptyNotice
            label={
              content().binary
                ? "Binary file — no preview."
                : `File is too large to preview (${Math.round(
                    content().size / 1024
                  )} KB).`
            }
          />
        }
        when={!content().binary && !content().tooLarge}
      >
        <CodeLines
          content={content().content}
          highlightLine={props.highlightLine}
        />
      </Show>
    )}
  </Show>
);

const FileBody = (props: {
  readonly content: FileContentDto | null;
  readonly view: FileTabView;
  readonly diff: FileDiffDto | null;
  readonly highlightLine?: number;
}) => (
  <Show
    fallback={
      <ContentBody
        content={props.content}
        highlightLine={props.highlightLine}
      />
    }
    when={props.view === "diff"}
  >
    <Show
      fallback={<EmptyNotice label="No changes in this scope." />}
      when={(props.diff?.unified.length ?? 0) > 0}
    >
      <DiffLines unified={props.diff?.unified ?? ""} />
    </Show>
  </Show>
);

export const FileViewer = (props: FileViewerProps) => {
  // Reading the request through an accessor keeps the reveal reactive even
  // though the tab body mounts once per active tab.
  const request = () => props.request?.();

  const [content, setContent] = createSignal<FileContentDto | null>(null);
  const [diff, setDiff] = createSignal<FileDiffDto | null>(null);
  const [view, setView] = createSignal<FileTabView>("file");
  const [highlightLine, setHighlightLine] = createSignal<number | undefined>(
    undefined
  );
  const [editorError, setEditorError] = createSignal<string | null>(null);

  const load = async (workspaceId: string, relativePath: string) => {
    const [contentDto, workingDiff] = await Promise.all([
      fetchWorkspaceFileContent(workspaceId, relativePath),
      fetchWorkspaceFileDiff(workspaceId, relativePath, "working"),
    ]);
    let resolvedDiff = workingDiff;
    if (resolvedDiff === null || resolvedDiff.unified.length === 0) {
      const branchDiff = await fetchWorkspaceFileDiff(
        workspaceId,
        relativePath,
        "branch"
      );
      if (branchDiff !== null && branchDiff.unified.length > 0) {
        resolvedDiff = branchDiff;
      }
    }
    setContent(contentDto);
    setDiff(resolvedDiff);
  };

  createEffect(
    () => [activeContextKey(), props.path] as const,
    ([workspaceId, relativePath]) => {
      if (relativePath.length === 0) {
        return;
      }
      void load(workspaceId, relativePath);
    }
  );

  // A new reveal request (e.g. another `Contents` hit in the same file) must
  // re-apply the surface and highlighted line even though the tab is reused.
  createEffect(request, (current) => {
    if (current === undefined) {
      return;
    }
    setView(current.view);
    setHighlightLine(current.line);
  });

  const hasDiff = () => (diff()?.unified.length ?? 0) > 0;
  const diffLabel = () => {
    const current = diff();
    if (current === null) {
      return "";
    }
    return current.scope === "branch" && current.baseBranch !== null
      ? `vs ${current.baseBranch}`
      : "Working tree";
  };

  const openExternalEditor = async () => {
    const absolutePath = content()?.absolutePath;
    if (absolutePath === undefined) {
      return;
    }
    setEditorError(null);
    const result = await openInEditor(absolutePath);
    if (!result.ok) {
      setEditorError(result.error ?? "Could not open the external editor.");
    }
  };

  return (
    <section
      aria-label={`File ${props.path}`}
      class="flex h-full flex-col"
      data-component="file-viewer"
    >
      <div class="border-border flex h-9 shrink-0 items-center gap-2 border-b px-3">
        <span class="text-foreground truncate text-xs font-medium">
          {props.path}
        </span>
        <Show when={hasDiff()}>
          <Segmented
            label="File view mode"
            onChange={setView}
            options={VIEW_OPTIONS}
            value={view()}
          />
        </Show>
        <Show when={diff() !== null && hasDiff()}>
          <span class="text-muted-foreground shrink-0 text-[10px]">
            {diffLabel()}
          </span>
          <span class="text-success shrink-0 text-[10px] tabular-nums">
            +{diff()?.additions ?? 0}
          </span>
          <span class="text-destructive shrink-0 text-[10px] tabular-nums">
            −{diff()?.deletions ?? 0}
          </span>
        </Show>
        <button
          class="border-border text-muted-foreground hover:text-foreground ml-auto shrink-0 cursor-pointer rounded-md border px-2 py-0.5 text-[11px] transition-colors"
          onClick={() => void openExternalEditor()}
          type="button"
        >
          Open in External Editor
        </button>
      </div>
      <Show when={editorError()}>
        {(message) => (
          <p class="text-destructive px-3 py-1 text-[11px]">{message()}</p>
        )}
      </Show>
      <div class="min-h-0 flex-1 overflow-hidden">
        <FileBody
          content={content()}
          diff={diff()}
          highlightLine={highlightLine()}
          view={view()}
        />
      </div>
    </section>
  );
};
