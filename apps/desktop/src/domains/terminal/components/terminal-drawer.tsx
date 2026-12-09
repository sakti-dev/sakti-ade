import { FiColumns, FiPlus, FiTerminal, FiTrash2, FiX } from "solid-icons/fi";
import { createEffect, createMemo, createSignal, For, Show } from "solid-js";

import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import { cn } from "~/shared/lib/cn";

import {
  activeTerminalGroupFor,
  activeTerminalIdFor,
  closeTerminal,
  createShellTerminal,
  hydrateWorkspaceTerminals,
  isTerminalDrawerOpen,
  MAX_TERMINALS_PER_GROUP,
  selectTerminal,
  selectTerminalGroup,
  setTerminalDrawerHeight,
  setTerminalDrawerOpen,
  splitActiveTerminal,
  terminalDrawerHeight,
  terminalGroupsFor,
  terminalsForWorkspace,
} from "../stores/terminal-store";
import { TerminalSurface } from "./terminal-surface";

/**
 * VS Code-style collapsible bottom terminal drawer spanning the center column.
 * Toggled via `Ctrl + \``; hosts `libghostty-vt` terminals, horizontal split
 * groups, and a right-side multi-tab switcher scoped per workspace.
 */
export const TerminalDrawer = () => {
  const workspaceId = createMemo(() => activeContextKey());
  const open = createMemo(() => isTerminalDrawerOpen(workspaceId()));
  const height = createMemo(() => terminalDrawerHeight(workspaceId()));
  const terminals = createMemo(() => terminalsForWorkspace(workspaceId()));
  const groups = createMemo(() => terminalGroupsFor(workspaceId()));
  const activeGroup = createMemo(() => activeTerminalGroupFor(workspaceId()));
  const activeId = createMemo(() => activeTerminalIdFor(workspaceId()));
  const [surfaceError, setSurfaceError] = createSignal<string | null>(null);

  const terminalsById = createMemo(() => {
    const map = new Map<string, ReturnType<typeof terminals>[number]>();
    for (const term of terminals()) {
      map.set(term.id, term);
    }
    return map;
  });

  const canSplit = createMemo(() => {
    const group = activeGroup();
    return (
      group !== null && group.terminalIds.length < MAX_TERMINALS_PER_GROUP
    );
  });

  createEffect(
    () => workspaceId(),
    (id) => {
      setSurfaceError(null);
      void hydrateWorkspaceTerminals(id);
    }
  );

  const startResize = (startEvent: PointerEvent): void => {
    startEvent.preventDefault();
    const startY = startEvent.clientY;
    const startHeight = height();
    const wsId = workspaceId();

    const onMove = (moveEvent: PointerEvent): void => {
      const delta = startY - moveEvent.clientY;
      setTerminalDrawerHeight(wsId, startHeight + delta);
    };

    const onUp = (): void => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  };

  return (
    <Show when={open() && groups().length > 0}>
      <section
        aria-label="Terminal drawer"
        class="border-border bg-card flex shrink-0 flex-col border-t"
        style={{ height: `${height()}px` }}
      >
        <div
          aria-hidden="true"
          class="hover:bg-primary/40 h-1 shrink-0 cursor-row-resize transition-colors"
          onPointerDown={startResize}
        />

        <div class="border-border flex h-8 shrink-0 items-center gap-2 border-b px-3">
          <span aria-hidden="true" class="text-muted-foreground inline-flex">
            <FiTerminal size={12} />
          </span>
          <span class="text-muted-foreground text-[11px] font-semibold tracking-wider uppercase">
            Terminal
          </span>
          <div class="ml-auto flex items-center gap-1">
            <Show when={activeGroup() !== null}>
              <button
                aria-label="Split terminal horizontally"
                class={cn(
                  "inline-flex h-5 w-5 items-center justify-center rounded transition-colors",
                  canSplit()
                    ? "text-muted-foreground hover:bg-accent hover:text-foreground cursor-pointer"
                    : "text-muted-foreground/40 cursor-not-allowed"
                )}
                disabled={!canSplit()}
                onClick={() => void splitActiveTerminal(workspaceId())}
                title={
                  canSplit()
                    ? "Split terminal horizontally"
                    : `Maximum ${MAX_TERMINALS_PER_GROUP} split panes reached`
                }
                type="button"
              >
                <FiColumns size={12} />
              </button>
            </Show>
            <button
              aria-label="New terminal"
              class="text-muted-foreground hover:bg-accent hover:text-foreground inline-flex h-5 w-5 cursor-pointer items-center justify-center rounded transition-colors"
              onClick={() => void createShellTerminal(workspaceId())}
              title="New terminal"
              type="button"
            >
              <FiPlus size={12} />
            </button>
            <button
              aria-label="Close terminal drawer"
              class="text-muted-foreground hover:bg-accent hover:text-foreground inline-flex h-5 w-5 cursor-pointer items-center justify-center rounded transition-colors"
              onClick={() => setTerminalDrawerOpen(workspaceId(), false)}
              title="Hide terminal (Ctrl+`)"
              type="button"
            >
              <FiX size={12} />
            </button>
          </div>
        </div>

        <Show when={surfaceError()}>
          {(msg) => (
            <div class="border-destructive/30 bg-destructive/10 text-destructive border-b px-3 py-1 text-xs">
              {msg()}
            </div>
          )}
        </Show>

        <div class="bg-background flex min-h-0 flex-1">
          <div class="relative min-w-0 flex-1">
            <Show
              fallback={
                <div class="text-muted-foreground flex h-full items-center justify-center text-xs">
                  <span>No active terminal. Click + to start a shell.</span>
                </div>
              }
              when={groups().length > 0}
            >
              <For each={groups()}>
                {(group) => {
                  const isGroupActive = () => activeGroup()?.id === group.id;
                  return (
                    <div
                      class={cn(
                        "divide-border h-full w-full divide-x",
                        isGroupActive() ? "flex" : "hidden"
                      )}
                      data-terminal-group={group.id}
                    >
                      <For each={group.terminalIds}>
                        {(termId) => {
                          const isFocused = () =>
                            isGroupActive() && activeId() === termId;
                          return (
                            <div
                              class="relative min-w-0 flex-1 p-1.5"
                              data-terminal-pane={termId}
                              onPointerDown={() =>
                                selectTerminal(workspaceId(), termId)
                              }
                            >
                              <TerminalSurface
                                onSurfaceError={setSurfaceError}
                                terminalId={termId}
                                visible={isFocused()}
                              />
                            </div>
                          );
                        }}
                      </For>
                    </div>
                  );
                }}
              </For>
            </Show>
          </div>

          <Show when={groups().length > 0}>
            <aside
              aria-label="Terminal tabs"
              class="border-border bg-card flex w-44 shrink-0 flex-col gap-0.5 overflow-y-auto border-l p-1"
            >
              <For each={groups()}>
                {(group) => {
                  const isSplit = () => group.terminalIds.length > 1;
                  const isGroupActive = () => activeGroup()?.id === group.id;
                  return (
                    <div class="flex flex-col gap-0.5">
                      <Show when={isSplit()}>
                        <button
                          class={cn(
                            "flex h-5 cursor-pointer items-center gap-1 rounded px-1.5 text-[10px] font-medium transition-colors",
                            isGroupActive()
                              ? "text-foreground"
                              : "text-muted-foreground hover:text-foreground"
                          )}
                          onClick={() =>
                            selectTerminalGroup(workspaceId(), group.id)
                          }
                          type="button"
                        >
                          <FiColumns size={10} />
                          <span>Side by side</span>
                        </button>
                      </Show>
                      <For each={group.terminalIds}>
                        {(termId) => {
                          const term = () => terminalsById().get(termId);
                          const isActive = () => activeId() === termId;
                          return (
                            <Show when={term()}>
                              {(t) => (
                                <div
                                  class={cn(
                                    "group flex h-7 items-center gap-1.5 rounded px-2 text-xs transition-colors",
                                    isSplit() && "pl-3.5",
                                    isActive()
                                      ? "bg-secondary text-foreground"
                                      : "text-muted-foreground hover:bg-secondary/60 hover:text-foreground"
                                  )}
                                >
                                  <button
                                    aria-current={isActive() ? "true" : undefined}
                                    class="flex min-w-0 flex-1 cursor-pointer items-center gap-1.5 text-left"
                                    onClick={() =>
                                      selectTerminal(workspaceId(), t().id)
                                    }
                                    title={t().command ?? t().cwd}
                                    type="button"
                                  >
                                    <span
                                      aria-hidden="true"
                                      class={cn(
                                        "inline-block h-1.5 w-1.5 shrink-0 rounded-full",
                                        t().status === "running"
                                          ? "bg-success"
                                          : t().exitCode !== undefined &&
                                              t().exitCode !== 0
                                            ? "bg-destructive"
                                            : "bg-muted-foreground/40"
                                      )}
                                    />
                                    <span class="truncate font-mono text-[11px]">
                                      {t().name}
                                    </span>
                                  </button>
                                  <button
                                    aria-label={`Kill ${t().name}`}
                                    class="text-muted-foreground hover:bg-destructive/15 hover:text-destructive inline-flex h-4 w-4 shrink-0 cursor-pointer items-center justify-center rounded opacity-0 transition-opacity group-hover:opacity-100"
                                    onClick={() =>
                                      void closeTerminal(workspaceId(), t().id)
                                    }
                                    title={`Kill ${t().name}`}
                                    type="button"
                                  >
                                    <FiTrash2 size={10} />
                                  </button>
                                </div>
                              )}
                            </Show>
                          );
                        }}
                      </For>
                    </div>
                  );
                }}
              </For>
            </aside>
          </Show>
        </div>
      </section>
    </Show>
  );
};
