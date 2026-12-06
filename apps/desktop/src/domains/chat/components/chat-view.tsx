import {
  FiCheck,
  FiChevronDown,
  FiEdit3,
  FiLock,
  FiShield,
} from "solid-icons/fi";
import { TbOutlineShieldExclamation } from "solid-icons/tb";
import { createEffect, createSignal, For, Show } from "solid-js";

import {
  activeProfile,
  DEFAULT_PROFILES,
  setActiveProfileId,
} from "~/domains/settings/stores/settings-store";
import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import { cn } from "~/shared/lib/cn";
import { createLogger } from "~/shared/lib/logger";
import { Popover, PopoverContent } from "~/shared/ui/popover";

import {
  activeSessionStore,
  cancelTurn,
  getDraft,
  isActiveTurnStatus,
  permissionMode,
  type PermissionMode,
  queuedPrompts,
  removeQueuedMessage,
  replyPermission,
  sendMessage,
  setDraft as persistDraft,
  setPermissionMode,
  steerQueuedMessage,
  workspaceStatus,
} from "../stores/chat-store";
import { permissionQueue } from "../stores/notification-queue-store";
import { MessageTimeline } from "./message-timeline";

const ProfileSelector = () => {
  const [open, setOpen] = createSignal(false);

  return (
    <Popover open={open()}>
      <button
        aria-expanded={open() ? "true" : "false"}
        aria-label="Select profile"
        class="text-muted-foreground hover:bg-accent hover:text-foreground inline-flex h-[26px] cursor-pointer items-center gap-1.5 rounded-md px-2 text-[11px] font-medium transition-colors"
        onClick={() => setOpen((prev) => !prev)}
        title={`${activeProfile().orchestrator} · ${activeProfile().leadModel} / ${activeProfile().workerModel}`}
        type="button"
      >
        <span>{activeProfile().name}</span>
        <span class="text-muted-foreground/70 hidden sm:inline">
          · {activeProfile().leadModel} / {activeProfile().workerModel}
        </span>
        <FiChevronDown size={11} />
      </button>
      <PopoverContent
        class="absolute right-0 bottom-[calc(100%+6px)] z-30 w-64 p-1.5"
        open={open()}
        side="top"
      >
        <div class="text-muted-foreground px-2 py-1 text-[10.5px] font-medium tracking-wider uppercase">
          Agent Profile
        </div>
        <div class="flex flex-col gap-0.5">
          <For each={DEFAULT_PROFILES}>
            {(profile) => {
              const isSelected = () => activeProfile().id === profile.id;
              return (
                <button
                  aria-label={profile.name}
                  class={cn(
                    "flex w-full items-center justify-between gap-2 rounded-md border px-2 py-1.5 text-left transition-colors",
                    isSelected()
                      ? "border-muted-foreground/50 bg-accent text-foreground"
                      : "text-muted-foreground hover:bg-accent hover:text-foreground border-transparent"
                  )}
                  onClick={() => {
                    setActiveProfileId(profile.id);
                    setOpen(false);
                  }}
                  type="button"
                >
                  <span class="flex min-w-0 flex-col gap-0.5">
                    <span class="text-xs font-medium">{profile.name}</span>
                    <span class="text-muted-foreground text-[10.5px]">
                      {profile.orchestrator} · {profile.leadModel} →{" "}
                      {profile.workerModel}
                    </span>
                  </span>
                  <Show when={isSelected()}>
                    <span aria-hidden="true" class="text-primary shrink-0">
                      <FiCheck size={13} />
                    </span>
                  </Show>
                </button>
              );
            }}
          </For>
        </div>
      </PopoverContent>
    </Popover>
  );
};

const PERMISSION_OPTIONS: readonly {
  id: PermissionMode;
  label: string;
}[] = [
  { id: "ask", label: "Ask for approval" },
  { id: "accept_edits", label: "Accept edits" },
  { id: "full_access", label: "Full access" },
];

const PermissionSelector = () => {
  const [open, setOpen] = createSignal(false);

  const renderIcon = (id: PermissionMode) => {
    if (id === "ask") {
      return <FiLock size={13} />;
    }
    if (id === "accept_edits") {
      return <FiEdit3 size={13} />;
    }
    return <TbOutlineShieldExclamation size={13} />;
  };

  return (
    <Popover open={open()}>
      <button
        aria-expanded={open() ? "true" : "false"}
        aria-label="Permission mode"
        class={cn(
          "hover:bg-accent inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded-md bg-transparent transition-colors",
          permissionMode() === "full_access"
            ? "text-amber-400"
            : "text-muted-foreground hover:text-foreground"
        )}
        onClick={() => setOpen((prev) => !prev)}
        title="Permission mode"
        type="button"
      >
        <Show
          fallback={<FiShield size={13} />}
          when={permissionMode() === "full_access"}
        >
          <TbOutlineShieldExclamation size={13} />
        </Show>
      </button>
      <PopoverContent
        class="absolute bottom-full left-0 mb-2 w-48 p-1.5"
        open={open()}
        side="top"
      >
        <div class="flex flex-col gap-0.5">
          <For each={PERMISSION_OPTIONS}>
            {(opt) => {
              const selected = () => permissionMode() === opt.id;
              return (
                <button
                  class={cn(
                    "hover:bg-accent flex w-full cursor-pointer items-center gap-2 rounded-md px-2 py-1.5 text-left text-xs transition-colors",
                    selected() && opt.id === "full_access"
                      ? "font-medium text-amber-400"
                      : selected()
                        ? "text-foreground font-medium"
                        : "text-muted-foreground"
                  )}
                  onClick={() => {
                    setPermissionMode(opt.id);
                    setOpen(false);
                  }}
                  type="button"
                >
                  {renderIcon(opt.id)}
                  <span class="flex-1">{opt.label}</span>
                  <Show when={selected()}>
                    <FiCheck size={12} />
                  </Show>
                </button>
              );
            }}
          </For>
        </div>
      </PopoverContent>
    </Popover>
  );
};

const QueuedPrompts = (props: { onEdit: (text: string) => void }) => (
  <Show when={queuedPrompts().length > 0}>
    <ul
      aria-label="Queued prompts"
      class="mx-auto flex w-full max-w-[720px] flex-col gap-1.5"
      data-testid="queued-prompts"
    >
      <For each={queuedPrompts()}>
        {(message, index) => (
          <li
            class="border-border bg-card flex items-center gap-2 rounded-lg border px-2.5 py-1.5 text-xs"
            data-message-id={message.id}
            data-testid="queued-prompt"
          >
            <span class="text-muted-foreground shrink-0 tabular-nums">
              {index() + 1}
            </span>
            <span
              class="text-foreground min-w-0 flex-1 truncate"
              title={message.text}
            >
              {message.text}
            </span>
            <div class="flex shrink-0 items-center gap-1">
              <button
                class="text-muted-foreground hover:bg-accent hover:text-foreground cursor-pointer rounded px-2 py-0.5 font-medium transition-colors"
                data-testid="steer-queued"
                onClick={() => steerQueuedMessage(message.id)}
                title={
                  index() === 0 ? "Interrupt & send (⌘⇧↵)" : "Interrupt & send"
                }
                type="button"
              >
                Interrupt &amp; send
              </button>
              <button
                class="text-muted-foreground hover:bg-accent hover:text-foreground cursor-pointer rounded px-2 py-0.5 transition-colors"
                data-testid="edit-queued"
                onClick={() => {
                  props.onEdit(message.text);
                  removeQueuedMessage(message.id);
                }}
                type="button"
              >
                Edit
              </button>
              <button
                class="text-muted-foreground hover:bg-accent hover:text-foreground cursor-pointer rounded px-2 py-0.5 transition-colors"
                data-testid="remove-queued"
                onClick={() => removeQueuedMessage(message.id)}
                type="button"
              >
                Remove
              </button>
            </div>
          </li>
        )}
      </For>
    </ul>
  </Show>
);

const Composer = () => {
  const [draft, setDraft] = createSignal(getDraft(activeContextKey()));

  const updateDraft = (value: string): void => {
    setDraft(value);
    persistDraft(activeContextKey(), value);
  };

  const canSend = () => draft().trim().length > 0;

  const submit = () => {
    if (!canSend()) {
      return;
    }
    sendMessage(draft());
    updateDraft("");
  };

  const handleKeyDown = (event: KeyboardEvent): void => {
    if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
      event.preventDefault();
      if (event.shiftKey) {
        // ⌘⇧↵ steers the head queued message (Interrupt & send).
        const head = queuedPrompts()[0];
        if (head !== undefined) {
          steerQueuedMessage(head.id);
        }
        return;
      }
      submit();
      return;
    }
    // Plain Enter sends when idle and queues when streaming; Shift+Enter
    // keeps the default textarea newline behavior.
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      submit();
    }
  };

  return (
    <div class="px-6 pt-2.5 pb-4">
      <QueuedPrompts onEdit={updateDraft} />
      <div class="border-input bg-muted focus-within:border-muted-foreground mx-auto mt-1.5 flex max-w-[720px] flex-col gap-2.5 rounded-xl border px-3.5 pt-3 pb-2.5">
        <textarea
          aria-label="Chat input"
          class="text-foreground placeholder:text-muted-foreground max-h-[140px] min-h-[22px] w-full resize-none border-none bg-transparent text-[13.5px] outline-none"
          onInput={(event) => updateDraft(event.currentTarget.value)}
          onKeyDown={handleKeyDown}
          placeholder="Ask anything, @ to mention files, / for commands"
          rows="1"
          value={draft()}
        />
        <div class="flex items-center justify-between">
          <div class="flex items-center gap-1">
            <button
              aria-label="Attach"
              class="text-muted-foreground hover:bg-accent hover:text-foreground inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded-md bg-transparent text-sm"
              title="Attach"
              type="button"
            >
              +
            </button>
            <PermissionSelector />
          </div>
          <div class="flex items-center gap-1.5">
            <ProfileSelector />
            <Show
              fallback={
                <button
                  aria-label="Send message"
                  class="bg-primary hover:not-disabled:bg-primary/90 disabled:bg-secondary disabled:text-muted-foreground inline-flex h-[26px] w-[26px] cursor-pointer items-center justify-center rounded-full text-sm text-white disabled:cursor-default"
                  disabled={!canSend()}
                  onClick={submit}
                  title="Send (↵)"
                  type="button"
                >
                  ↑
                </button>
              }
              when={isActiveTurnStatus(workspaceStatus()[activeContextKey()])}
            >
              <button
                aria-label="Stop turn"
                class="inline-flex h-[26px] w-[26px] cursor-pointer items-center justify-center rounded-full bg-red-500 text-[11px] text-white hover:not-disabled:bg-red-400"
                data-testid="stop-turn"
                onClick={cancelTurn}
                title="Stop (■)"
                type="button"
              >
                ■
              </button>
            </Show>
          </div>
        </div>
      </div>
    </div>
  );
};

const ActivePermissionBanner = () => {
  const log = createLogger({
    domain: "CHAT",
    module: "ActivePermissionBanner",
  });
  const activePermissions = () =>
    permissionQueue().filter((p) => p.workspaceId === activeContextKey());

  createEffect(
    () => ({
      activeWorkspace: activeContextKey(),
      totalQueued: permissionQueue().length,
      matching: activePermissions().map((p) => ({
        id: p.id,
        title: p.title,
        workspaceId: p.workspaceId,
      })),
    }),
    (state) => {
      if (state.totalQueued > 0) {
        log.info("permission_banner_state", state);
      }
    }
  );

  return (
    <Show when={activePermissions().length > 0}>
      <div class="px-6 pt-2">
        <div class="mx-auto flex max-w-[720px] flex-col gap-2">
          <For each={activePermissions()}>
            {(perm) => (
              <div
                class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs"
                data-permission-id={perm.id}
                role="region"
              >
                <div class="flex min-w-0 flex-1 items-center gap-2">
                  <span class="inline-flex shrink-0 text-amber-400">
                    <TbOutlineShieldExclamation size={16} />
                  </span>
                  <span
                    class="text-foreground truncate font-medium"
                    title={perm.title}
                  >
                    {perm.title}
                  </span>
                </div>
                <div class="flex shrink-0 items-center gap-1.5">
                  <button
                    class="cursor-pointer rounded bg-zinc-100 px-2.5 py-1 font-medium text-zinc-900 hover:bg-zinc-200"
                    onClick={() => replyPermission(perm, perm.approveOptionId)}
                    type="button"
                  >
                    Approve
                  </button>
                  <Show when={perm.approveAlwaysOptionId}>
                    {(alwaysOpt) => (
                      <button
                        class="border-border text-foreground hover:bg-accent cursor-pointer rounded border px-2.5 py-1"
                        onClick={() => replyPermission(perm, alwaysOpt())}
                        type="button"
                      >
                        Allow session
                      </button>
                    )}
                  </Show>
                  <button
                    class="border-border text-muted-foreground hover:bg-accent hover:text-foreground cursor-pointer rounded border px-2.5 py-1"
                    onClick={() => replyPermission(perm, perm.denyOptionId)}
                    type="button"
                  >
                    Deny
                  </button>
                </div>
              </div>
            )}
          </For>
        </div>
      </div>
    </Show>
  );
};

export const ChatView = () => (
  <div class="flex h-full min-h-0 flex-col">
    <MessageTimeline
      class="min-h-0 flex-1 px-6 py-7"
      sessionId={activeContextKey()}
      turns={() => activeSessionStore.store.turns}
    />
    <ActivePermissionBanner />
    <Composer />
  </div>
);
