import type { ConfigOptionDto, HarnessAvailabilityDto } from "@sakti-code/server";
import { FiCheck, FiChevronDown, FiEdit3, FiLock, FiShield } from "solid-icons/fi";
import { TbOutlineAlertTriangle, TbOutlineShieldExclamation } from "solid-icons/tb";
import { createEffect, createMemo, createSignal, For, onSettled, Show } from "solid-js";

import { OnboardingCard } from "~/domains/project/components/onboarding-banner";
import {
  activeProfile,
  activeProfileId,
  profileList,
  refreshHarnessCatalog as refreshProfileCatalog,
  refreshProfiles,
  selectActiveProfile,
} from "~/domains/settings/stores/profiles-store";
import { MissionActions } from "~/domains/workspace/components/mission-actions";
import { OrchestratorDag } from "~/domains/workspace/components/orchestrator-dag";
import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import { cn } from "~/shared/lib/cn";
import { createLogger } from "~/shared/lib/logger";
import { Popover, PopoverContent } from "~/shared/ui/popover";

import {
  activeSessionStore,
  answerQuestion,
  cancelTurn,
  dismissSignIn,
  getDraft,
  harnesses,
  isActiveTurnStatus,
  overridesProfile,
  permissionMode,
  promptSteers,
  resetToProfile,
  queuedPrompts,
  removeQueuedMessage,
  replyPermission,
  sendMessage,
  setDraft as persistDraft,
  setPermissionMode,
  setWorkspaceConfig,
  setWorkspaceHarness,
  signInRequired,
  steerQueuedMessage,
  workspaceConfig,
  workspaceHarnessId,
  workspaceStatus,
} from "../stores/chat-store";
import type { PermissionMode } from "../stores/chat-store";
import { permissionQueue } from "../stores/notification-queue-store";
import type {
  PermissionQuestion,
  PermissionQuestionField,
  QueuedPermission,
} from "../stores/notification-queue-store";
import { MessageTimeline } from "./message-timeline";

const THINKING_CONFIG_IDS = new Set(["thinking", "thought_level"]);

const findAll = (
  configOptions: readonly ConfigOptionDto[],
  id: string,
): ConfigOptionDto | undefined => configOptions.find((option) => option.id === id);

/**
 * Graceful placeholder for the compact selectors before a session publishes
 * its `configOptions` (no turn has opened yet, or a harness offers none).
 */
const SelectorPlaceholder = (props: { ariaLabel: string; label: string }) => (
  <button
    aria-label={props.ariaLabel}
    class="text-muted-foreground/60 inline-flex h-[26px] cursor-default items-center gap-1.5 rounded-md px-2 text-[11px] font-medium"
    disabled
    title="Model options load when a session opens"
    type="button"
  >
    <span>{props.label}</span>
    <FiChevronDown size={11} />
  </button>
);

/** Compact live Model selector driven by ACP `configOptions`. */
const ModelSelector = () => {
  const [open, setOpen] = createSignal(false);

  const modelOption = createMemo(() => {
    const config = workspaceConfig();
    return config === undefined ? undefined : findAll(config.configOptions, "model");
  });

  const choices = createMemo(() => modelOption()?.options ?? []);

  const selectedChoice = createMemo(() => {
    const selectedValue = workspaceConfig()?.selected.modelId;
    return choices().find((choice) => choice.value === selectedValue);
  });

  const label = () => selectedChoice()?.name ?? workspaceConfig()?.selected.modelId ?? "Model";

  return (
    <Show
      fallback={<SelectorPlaceholder ariaLabel="Select model" label="Model" />}
      when={choices().length > 0}
    >
      <Popover open={open()}>
        <button
          aria-expanded={open() ? "true" : "false"}
          aria-label="Select model"
          class="text-muted-foreground hover:bg-accent hover:text-foreground inline-flex h-[26px] cursor-pointer items-center gap-1.5 rounded-md px-2 text-[11px] font-medium transition-colors"
          onClick={() => setOpen((prev) => !prev)}
          title={`Model · ${label()}`}
          type="button"
        >
          <span class="max-w-[180px] truncate">{label()}</span>
          <FiChevronDown size={11} />
        </button>
        <PopoverContent
          class="absolute right-0 bottom-[calc(100%+6px)] z-30 w-64 p-1.5"
          open={open()}
          side="top"
        >
          <div class="text-muted-foreground px-2 py-1 text-[10.5px] font-medium tracking-wider uppercase">
            Model
          </div>
          <div class="flex flex-col gap-0.5">
            <For each={choices()}>
              {(choice) => {
                const isSelected = () => workspaceConfig()?.selected.modelId === choice.value;
                return (
                  <button
                    aria-label={choice.name}
                    class={cn(
                      "flex w-full items-center justify-between gap-2 rounded-md border px-2 py-1.5 text-left transition-colors",
                      isSelected()
                        ? "border-muted-foreground/50 bg-accent text-foreground"
                        : "text-muted-foreground hover:bg-accent hover:text-foreground border-transparent",
                    )}
                    onClick={() => {
                      setWorkspaceConfig("model", choice.value);
                      setOpen(false);
                    }}
                    type="button"
                  >
                    <span class="flex min-w-0 flex-col gap-0.5">
                      <span class="text-xs font-medium">{choice.name}</span>
                      <Show when={choice.meta?.thinkingLevels}>
                        {(levels) => (
                          <span class="text-muted-foreground text-[10.5px]">
                            Thinking: {levels().join(" · ")}
                          </span>
                        )}
                      </Show>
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
    </Show>
  );
};

/** Compact live Thinking selector, filtered by `_meta.thinking_levels`. */
const ThinkingSelector = () => {
  const [open, setOpen] = createSignal(false);

  const thinkingOption = createMemo(() => {
    const config = workspaceConfig();
    return config === undefined
      ? undefined
      : config.configOptions.find((option) => THINKING_CONFIG_IDS.has(option.id));
  });

  const choices = createMemo(() => {
    const option = thinkingOption();
    if (option === undefined) {
      return [];
    }
    const config = workspaceConfig();
    const modelChoice =
      config === undefined
        ? undefined
        : findAll(config.configOptions, "model")?.options.find(
            (choice) => choice.value === config.selected.modelId,
          );
    const allowedLevels = modelChoice?.meta?.thinkingLevels;
    if (allowedLevels === undefined || allowedLevels.length === 0) {
      return [...option.options];
    }
    return option.options.filter((choice) => allowedLevels.includes(choice.value));
  });

  const label = () => {
    const selectedValue = workspaceConfig()?.selected.thinkingLevel;
    // Label lookup uses the unfiltered choices: the selected level can stay
    // valid even when a given model filters it out of the menu.
    const choice = thinkingOption()?.options.find((c) => c.value === selectedValue);
    return choice?.name ?? selectedValue ?? "Thinking";
  };

  return (
    <Show
      fallback={<SelectorPlaceholder ariaLabel="Select thinking" label="Thinking" />}
      when={choices().length > 0}
    >
      <Popover open={open()}>
        <button
          aria-expanded={open() ? "true" : "false"}
          aria-label="Select thinking"
          class="text-muted-foreground hover:bg-accent hover:text-foreground inline-flex h-[26px] cursor-pointer items-center gap-1.5 rounded-md px-2 text-[11px] font-medium transition-colors"
          onClick={() => setOpen((prev) => !prev)}
          title={`Thinking · ${label()}`}
          type="button"
        >
          <span>{label()}</span>
          <FiChevronDown size={11} />
        </button>
        <PopoverContent
          class="absolute right-0 bottom-[calc(100%+6px)] z-30 w-48 p-1.5"
          open={open()}
          side="top"
        >
          <div class="text-muted-foreground px-2 py-1 text-[10.5px] font-medium tracking-wider uppercase">
            Thinking
          </div>
          <div class="flex flex-col gap-0.5">
            <For each={choices()}>
              {(choice) => {
                const isSelected = () => workspaceConfig()?.selected.thinkingLevel === choice.value;
                return (
                  <button
                    aria-label={choice.name}
                    class={cn(
                      "flex w-full items-center justify-between gap-2 rounded-md border px-2 py-1.5 text-left transition-colors",
                      isSelected()
                        ? "border-muted-foreground/50 bg-accent text-foreground"
                        : "text-muted-foreground hover:bg-accent hover:text-foreground border-transparent",
                    )}
                    onClick={() => {
                      const option = thinkingOption();
                      if (option !== undefined) {
                        setWorkspaceConfig(option.id, choice.value);
                      }
                      setOpen(false);
                    }}
                    type="button"
                  >
                    <span class="text-xs font-medium">{choice.name}</span>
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
    </Show>
  );
};

/**
 * Compact Harness chip (`Mistral Vibe` / `Antigravity`) beside Model and
 * Thinking. Switching is only allowed while the workspace is idle: the server
 * tears down just that workspace's subprocess and hands off from SQLite.
 */
const HARNESS_LABELS: Record<string, string> = {
  antigravity: "Antigravity",
  "vibe-acp": "Mistral Vibe",
};

/** One-line capability summary of a harness option (`agy` steers). */
const harnessDescription = (entry: HarnessAvailabilityDto): string => {
  if (!entry.available) {
    return entry.reason ?? "Not installed";
  }
  return entry.promptSteers ? "Steer · concurrent prompts" : "Interrupt & send";
};

/** Queued-prompt action label and tooltip for the active harness. */
const steerAction = (
  steers: boolean,
  isHead: boolean,
): { label: string; title: string; mode: "concurrent" | "interrupt" } => {
  if (steers) {
    return {
      label: "Steer",
      mode: "concurrent",
      title: "Steer (concurrent prompt)",
    };
  }
  return {
    label: "Interrupt & send",
    mode: "interrupt",
    title: isHead ? "Interrupt & send (⌘⇧↵)" : "Interrupt & send",
  };
};

/**
 * Active **Profile** pill beside Harness · Model · Thinking. The role matrix
 * itself lives in `#/settings`; the composer only switches Profiles and can
 * drop a workspace back to the Profile default once it has been overridden.
 */
const ProfileChip = () => {
  const [open, setOpen] = createSignal(false);

  const label = () => activeProfile()?.name ?? profileList()[0]?.name ?? "Profile";

  return (
    <div class="flex items-center gap-1">
      <Popover open={open()}>
        <button
          aria-expanded={open() ? "true" : "false"}
          aria-label="Select profile"
          class={cn(
            "inline-flex h-[26px] cursor-pointer items-center gap-1.5 rounded-md px-2 text-[11px] font-medium transition-colors",
            "text-muted-foreground hover:bg-accent hover:text-foreground",
          )}
          data-profile-id={activeProfileId()}
          onClick={() => setOpen((prev) => !prev)}
          title={`Profile · ${label()}`}
          type="button"
        >
          <span class="max-w-[110px] truncate">{label()}</span>
          <FiChevronDown size={11} />
        </button>
        <PopoverContent
          class="absolute right-0 bottom-[calc(100%+6px)] z-30 w-52 p-1.5"
          open={open()}
          side="top"
        >
          <div class="text-muted-foreground px-2 py-1 text-[10.5px] font-medium tracking-wider uppercase">
            Profile
          </div>
          <div class="flex max-h-56 flex-col gap-0.5 overflow-y-auto">
            <For each={profileList()}>
              {(profile) => {
                const isSelected = () => profile.id === activeProfileId();
                return (
                  <button
                    aria-label={profile.name}
                    class={cn(
                      "flex w-full cursor-pointer items-center justify-between gap-2 rounded-md border px-2 py-1.5 text-left text-[11.5px] transition-colors",
                      isSelected()
                        ? "border-muted-foreground/50 bg-accent text-foreground"
                        : "text-muted-foreground hover:bg-accent hover:text-foreground border-transparent",
                    )}
                    data-testid={`profile-option-${profile.id}`}
                    onClick={() => {
                      void selectActiveProfile(profile.id);
                      setOpen(false);
                    }}
                    type="button"
                  >
                    <span class="truncate">{profile.name}</span>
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
      <Show when={overridesProfile()}>
        <button
          aria-label="Reset to Profile default"
          class="text-muted-foreground hover:bg-accent hover:text-foreground inline-flex h-[26px] cursor-pointer items-center rounded-md px-1.5 text-[10.5px] font-medium transition-colors"
          data-testid="reset-to-profile"
          onClick={resetToProfile}
          title="Reset to Profile default"
          type="button"
        >
          Reset
        </button>
      </Show>
    </div>
  );
};

const HarnessSelector = () => {
  const [open, setOpen] = createSignal(false);

  const catalog = createMemo(() => harnesses());

  /**
   * The active harness, synthesised from the workspace config when the
   * `GET /harnesses` catalog has not answered yet (or does not list it), so
   * the chip never flashes the wrong label.
   */
  const active = createMemo<HarnessAvailabilityDto>(() => {
    const harnessId = workspaceHarnessId();
    const known = catalog().find((entry) => entry.id === harnessId);
    if (known !== undefined) {
      return known;
    }
    const [first] = catalog();
    if (first !== undefined && harnessId === first.id) {
      return first;
    }
    return {
      available: true,
      binaryPath: null,
      binaryPathOverride: null,
      command: harnessId,
      configOptions: [],
      id: harnessId,
      label: HARNESS_LABELS[harnessId] ?? harnessId,
      promptSteers: promptSteers(),
      signInRequired: false,
    };
  });

  const options = createMemo(() => {
    const current = active();
    const known = catalog();
    return known.some((entry) => entry.id === current.id) ? known : [current, ...known];
  });

  const busy = () => isActiveTurnStatus(workspaceStatus()[activeContextKey()]) === true;

  return (
    <Popover open={open()}>
      <button
        aria-expanded={open() ? "true" : "false"}
        aria-label="Select harness"
        class={cn(
          "inline-flex h-[26px] cursor-pointer items-center gap-1.5 rounded-md px-2 text-[11px] font-medium transition-colors",
          "text-muted-foreground hover:bg-accent hover:text-foreground",
          busy() && "cursor-default opacity-60",
        )}
        data-harness-id={active().id}
        disabled={busy()}
        onClick={() => setOpen((prev) => !prev)}
        title={
          busy() ? "Finish the turn before switching harnesses" : `Harness · ${active().label}`
        }
        type="button"
      >
        <span class="max-w-[140px] truncate">{active().label}</span>
        <FiChevronDown size={11} />
      </button>
      <PopoverContent
        class="absolute right-0 bottom-[calc(100%+6px)] z-30 w-56 p-1.5"
        open={open()}
        side="top"
      >
        <div class="text-muted-foreground px-2 py-1 text-[10.5px] font-medium tracking-wider uppercase">
          Harness
        </div>
        <div class="flex flex-col gap-0.5">
          <For each={options()}>
            {(entry) => {
              const isSelected = () => entry.id === workspaceHarnessId();
              return (
                <button
                  aria-label={entry.label}
                  class={cn(
                    "flex w-full items-center justify-between gap-2 rounded-md border px-2 py-1.5 text-left transition-colors",
                    isSelected()
                      ? "border-muted-foreground/50 bg-accent text-foreground"
                      : "text-muted-foreground hover:bg-accent hover:text-foreground border-transparent",
                    entry.available ? "cursor-pointer" : "cursor-default",
                  )}
                  data-testid={`harness-option-${entry.id}`}
                  onClick={() => {
                    if (!entry.available) {
                      return;
                    }
                    setWorkspaceHarness(entry.id);
                    setOpen(false);
                  }}
                  type="button"
                >
                  <span class="flex min-w-0 flex-col gap-0.5">
                    <span class="text-xs font-medium">{entry.label}</span>
                    <span class="text-muted-foreground text-[10.5px]">
                      {harnessDescription(entry)}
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
            : "text-muted-foreground hover:text-foreground",
        )}
        onClick={() => setOpen((prev) => !prev)}
        title="Permission mode"
        type="button"
      >
        <Show fallback={<FiShield size={13} />} when={permissionMode() === "full_access"}>
          <TbOutlineShieldExclamation size={13} />
        </Show>
      </button>
      <PopoverContent class="absolute bottom-full left-0 mb-2 w-48 p-1.5" open={open()} side="top">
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
                        : "text-muted-foreground",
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
            <span class="text-muted-foreground shrink-0 tabular-nums">{index() + 1}</span>
            <span class="text-foreground min-w-0 flex-1 truncate" title={message.text}>
              {message.text}
            </span>
            <div class="flex shrink-0 items-center gap-1">
              <button
                class="text-muted-foreground hover:bg-accent hover:text-foreground cursor-pointer rounded px-2 py-0.5 font-medium transition-colors"
                data-steer-mode={steerAction(promptSteers(), index() === 0).mode}
                data-testid="steer-queued"
                onClick={() => steerQueuedMessage(message.id)}
                title={steerAction(promptSteers(), index() === 0).title}
                type="button"
              >
                {steerAction(promptSteers(), index() === 0).label}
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

  // The pill and the role pickers read the SQLite-backed catalog; both calls
  // degrade to the cached store state when the runtime is offline.
  onSettled(() => {
    void refreshProfiles();
    void refreshProfileCatalog();
  });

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
            <ProfileChip />
            <HarnessSelector />
            <ModelSelector />
            <ThinkingSelector />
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

/** Security-warning strip surfaced from `_meta["agy.security.warning"]`. */
const SecurityWarning = (props: { warning: string }) => (
  <div
    class="flex items-start gap-1.5 rounded-md border border-amber-500/40 bg-amber-500/10 px-2 py-1 text-[11px] text-amber-300"
    data-testid="permission-warning"
    role="alert"
  >
    <span class="mt-0.5 shrink-0">
      <TbOutlineAlertTriangle size={12} />
    </span>
    <span class="min-w-0 flex-1">{props.warning}</span>
  </div>
);

const QUESTION_INPUT_CLASS =
  "border-border bg-background text-foreground focus:border-muted-foreground rounded border px-2 py-1 text-xs outline-none";

const QUESTION_LABEL_CLASS =
  "text-muted-foreground text-[10.5px] font-medium tracking-wide uppercase";

const selectedValues = (value: string | readonly string[] | undefined): readonly string[] => {
  if (value === undefined || typeof value === "string") {
    return [];
  }
  return value;
};

const toggleSelected = (
  value: string | readonly string[] | undefined,
  option: string,
): readonly string[] => {
  const current = selectedValues(value);
  return current.includes(option)
    ? current.filter((entry) => entry !== option)
    : [...current, option];
};

const multiSelectChipClass = (selected: boolean): string =>
  cn(
    "inline-flex cursor-pointer items-center gap-1.5 rounded border px-2 py-1 font-mono text-[11px] transition-colors",
    selected
      ? "border-primary bg-primary/15 text-foreground"
      : "border-border bg-secondary text-muted-foreground hover:bg-accent hover:text-foreground",
  );

const initialAnswer = (field: PermissionQuestionField): string | readonly string[] => {
  if (field.type === "multi_select") {
    return [];
  }
  if (field.type === "choice") {
    return field.options?.[0]?.value ?? "";
  }
  return "";
};

/** Docked toggle chips for `multi_select`, `<select>` for `choice`, text otherwise. */
const QuestionFieldInput = (props: {
  readonly field: PermissionQuestionField;
  readonly id: string;
  readonly value: string | readonly string[] | undefined;
  readonly onChange: (value: string | readonly string[]) => void;
}) => {
  if (props.field.type === "multi_select" && (props.field.options?.length ?? 0) > 0) {
    return (
      <div
        aria-labelledby={`${props.id}-label`}
        class="flex flex-wrap gap-1.5"
        id={props.id}
        role="group"
      >
        <For each={props.field.options ?? []}>
          {(option) => {
            const selected = () => selectedValues(props.value).includes(option.value);
            return (
              <button
                aria-pressed={selected() ? "true" : "false"}
                class={multiSelectChipClass(selected())}
                data-testid={`question-option-${props.field.name}-${option.value}`}
                onClick={() => props.onChange(toggleSelected(props.value, option.value))}
                type="button"
              >
                <Show when={selected()}>
                  <FiCheck aria-hidden="true" size={11} />
                </Show>
                {option.label}
              </button>
            );
          }}
        </For>
      </div>
    );
  }

  if (props.field.type === "choice" && (props.field.options?.length ?? 0) > 0) {
    return (
      <select
        class={QUESTION_INPUT_CLASS}
        id={props.id}
        onChange={(event) => props.onChange(event.currentTarget.value)}
        value={typeof props.value === "string" ? props.value : ""}
      >
        <For each={props.field.options ?? []}>
          {(option) => <option value={option.value}>{option.label}</option>}
        </For>
      </select>
    );
  }

  return (
    <input
      class={QUESTION_INPUT_CLASS}
      id={props.id}
      onInput={(event) => props.onChange(event.currentTarget.value)}
      placeholder={props.field.placeholder ?? ""}
      value={typeof props.value === "string" ? props.value : ""}
    />
  );
};

/**
 * Inline `ask_question` questionnaire (`elicitation/create` or an
 * `interaction_` permission fallback). Answers travel back with the reply;
 * `multi_select` fields submit a string array.
 */
const QuestionForm = (props: { permission: QueuedPermission; question: PermissionQuestion }) => {
  const [answers, setAnswers] = createSignal<Record<string, string | readonly string[]>>(
    Object.fromEntries(
      props.question.fields.map((field) => [field.name, initialAnswer(field)]),
    ),
  );

  const update = (name: string, value: string | readonly string[]): void => {
    setAnswers((prev) => ({ ...prev, [name]: value }));
  };

  return (
    <div class="flex w-full flex-col gap-2" data-testid="question-card">
      <div class="text-foreground text-xs font-medium">{props.question.message}</div>
      <For each={props.question.fields}>
        {(field) => {
          const fieldId = `question-${props.permission.id}-${field.name}`;
          return (
            <div class="flex flex-col gap-1">
              <Show
                fallback={
                  <label class={QUESTION_LABEL_CLASS} for={fieldId}>
                    {field.label}
                  </label>
                }
                when={field.type === "multi_select"}
              >
                <span class={QUESTION_LABEL_CLASS} id={`${fieldId}-label`}>
                  {field.label}
                </span>
              </Show>
              <QuestionFieldInput
                field={field}
                id={fieldId}
                onChange={(value) => update(field.name, value)}
                value={answers()[field.name]}
              />
            </div>
          );
        }}
      </For>
      <div class="flex items-center justify-end gap-1.5">
        <button
          class="border-border text-muted-foreground hover:bg-accent hover:text-foreground cursor-pointer rounded border px-2.5 py-1"
          data-testid="question-decline"
          onClick={() => answerQuestion(props.permission, "decline", {})}
          type="button"
        >
          Decline
        </button>
        <button
          class="cursor-pointer rounded bg-zinc-100 px-2.5 py-1 font-medium text-zinc-900 hover:bg-zinc-200"
          data-testid="question-submit"
          onClick={() => answerQuestion(props.permission, "accept", answers())}
          type="button"
        >
          Submit
        </button>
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
    },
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
                data-question={perm.question === undefined ? undefined : "true"}
                role="region"
              >
                <div class="flex min-w-0 flex-1 items-center gap-2">
                  <span class="inline-flex shrink-0 text-amber-400">
                    <TbOutlineShieldExclamation size={16} />
                  </span>
                  <span class="text-foreground truncate font-medium" title={perm.title}>
                    {perm.title}
                  </span>
                </div>
                <Show when={perm.warning}>
                  {(warning) => (
                    <div class="w-full">
                      <SecurityWarning warning={warning()} />
                    </div>
                  )}
                </Show>
                <Show
                  when={perm.question}
                  fallback={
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
                  }
                >
                  {(question) => <QuestionForm permission={perm} question={question()} />}
                </Show>
              </div>
            )}
          </For>
        </div>
      </div>
    </Show>
  );
};

/**
 * Actionable antigravity sign-in banner: `agy` answers `-32000 Authentication
 * required` until the user runs `agy --login` on the host.
 */
const SignInBanner = () => (
  <Show when={signInRequired()}>
    <div class="px-6 pt-2">
      <div
        class="mx-auto flex max-w-[720px] items-center justify-between gap-3 rounded-lg border border-amber-500/40 bg-amber-500/10 px-3 py-2 text-xs"
        data-testid="sign-in-banner"
        role="alert"
      >
        <div class="flex min-w-0 items-center gap-2">
          <span class="inline-flex shrink-0 text-amber-400">
            <TbOutlineShieldExclamation size={16} />
          </span>
          <div class="flex min-w-0 flex-col">
            <span class="text-foreground font-medium">Sign in with agy --login</span>
            <span class="text-muted-foreground truncate">
              Antigravity needs your host Google credentials before it can run turns.
            </span>
          </div>
        </div>
        <button
          class="border-border text-muted-foreground hover:bg-accent hover:text-foreground shrink-0 cursor-pointer rounded border px-2.5 py-1"
          onClick={dismissSignIn}
          type="button"
        >
          Dismiss
        </button>
      </div>
    </div>
  </Show>
);

export const ChatView = () => (
  <div class="flex h-full min-h-0 flex-col">
    <OrchestratorDag />
    <MessageTimeline
      class="min-h-0 flex-1 px-6 py-7"
      sessionId={activeContextKey()}
      turns={() => activeSessionStore.store.turns}
    />
    <OnboardingCard />
    <MissionActions />
    <SignInBanner />
    <ActivePermissionBanner />
    <Composer />
  </div>
);
