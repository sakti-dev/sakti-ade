import { FiCheck, FiChevronDown } from "solid-icons/fi";
import { createSignal, For, Show } from "solid-js";

import {
  activeProfile,
  DEFAULT_PROFILES,
  setActiveProfileId,
} from "~/domains/settings/stores/settings-store";
import { cn } from "~/shared/lib/cn";
import { Popover, PopoverContent } from "~/shared/ui/popover";

import { sendMessage, thread } from "../stores/chat-store";
import type { ChatMessage } from "../stores/chat-store";

const UserMessage = (props: { message: ChatMessage }) => (
  <div class="border-border bg-secondary text-foreground max-w-[78%] self-end rounded-[10px] border px-3.5 py-2.5 text-[13.5px] leading-relaxed">
    {props.message.content}
  </div>
);

const AgentMessage = (props: { message: ChatMessage }) => (
  <div class="flex flex-col gap-2.5">
    <div class="text-foreground text-[13.5px] leading-[1.65]">
      {props.message.content}
    </div>
  </div>
);

const MessageList = () => (
  <div
    aria-label="Chat"
    class="min-h-0 flex-1 overflow-y-auto px-6 py-7"
    role="log"
  >
    <div class="mx-auto flex max-w-[720px] flex-col gap-6">
      <For each={thread()}>
        {(message) =>
          message.role === "user" ? (
            <UserMessage message={message} />
          ) : (
            <AgentMessage message={message} />
          )
        }
      </For>
    </div>
  </div>
);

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

const Composer = () => {
  const [draft, setDraft] = createSignal("");

  const canSend = () => draft().trim().length > 0;

  const submit = () => {
    if (!canSend()) {
      return;
    }
    sendMessage(draft());
    setDraft("");
  };

  const handleKeyDown = (event: KeyboardEvent): void => {
    if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
      event.preventDefault();
      submit();
    }
  };

  return (
    <div class="px-6 pt-2.5 pb-4">
      <div class="border-input bg-muted focus-within:border-muted-foreground mx-auto flex max-w-[720px] flex-col gap-2.5 rounded-xl border px-3.5 pt-3 pb-2.5">
        <textarea
          aria-label="Chat input"
          class="text-foreground placeholder:text-muted-foreground max-h-[140px] min-h-[22px] w-full resize-none border-none bg-transparent text-[13.5px] outline-none"
          onInput={(event) => setDraft(event.currentTarget.value)}
          onKeyDown={handleKeyDown}
          placeholder="Ask anything, @ to mention files, / for commands"
          rows="1"
          value={draft()}
        />
        <div class="flex items-center justify-between">
          <button
            aria-label="Attach"
            class="text-muted-foreground hover:bg-accent hover:text-foreground inline-flex h-6 w-6 cursor-pointer items-center justify-center rounded-md bg-transparent text-sm"
            title="Attach"
            type="button"
          >
            +
          </button>
          <div class="flex items-center gap-1.5">
            <ProfileSelector />
            <button
              aria-label="Send message"
              class="bg-primary hover:not-disabled:bg-primary/90 disabled:bg-secondary disabled:text-muted-foreground inline-flex h-[26px] w-[26px] cursor-pointer items-center justify-center rounded-full text-sm text-white disabled:cursor-default"
              disabled={!canSend()}
              onClick={submit}
              title="Send (⌘↵)"
              type="button"
            >
              ↑
            </button>
          </div>
        </div>
      </div>
    </div>
  );
};

export const ChatView = () => (
  <div class="flex h-full min-h-0 flex-col">
    <MessageList />
    <Composer />
  </div>
);
