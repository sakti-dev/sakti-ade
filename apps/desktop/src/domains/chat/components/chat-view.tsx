import type { ConfigOptionDto, ProfileRoleId } from "@sakti-code/server";
import {
  FiCheck,
  FiChevronDown,
  FiEdit3,
  FiLock,
  FiPaperclip,
  FiX,
} from "solid-icons/fi";
import {
  TbOutlineAlertTriangle,
  TbOutlineShieldExclamation,
} from "solid-icons/tb";
import {
  createEffect,
  createMemo,
  createSignal,
  For,
  onSettled,
  Show,
} from "solid-js";

import { OnboardingCard } from "~/domains/project/components/onboarding-banner";
import {
  activeProfile,
  activeProfileId,
  HARNESS_DEFAULT_LABEL,
  PROFILE_ROLE_IDS,
  profileList,
  refreshHarnessCatalog as refreshProfileCatalog,
  refreshProfiles,
  roleConfigOf,
  selectActiveProfile,
} from "~/domains/settings/stores/profiles-store";
import { OrchestratorDag } from "~/domains/workspace/components/orchestrator-dag";
import {
  activeContextKey,
  activeWorkspace,
} from "~/domains/workspace/stores/workspace-store";
import { cn } from "~/shared/lib/cn";
import { createLogger } from "~/shared/lib/logger";
import { Popover, PopoverContent } from "~/shared/ui/popover";

import {
  activeSessionStore,
  cancelTurn,
  dismissSignIn,
  getDraft,
  harnesses,
  isActiveTurnStatus,
  overridesProfile,
  permissionMode,
  promptSteers,
  queuedPrompts,
  removeQueuedMessage,
  replyPermission,
  resetToProfile,
  sendMessage,
  setDraft as persistDraft,
  setPermissionMode,
  signInRequired,
  steerQueuedMessage,
  workspaceConfig,
  workspaceHarnessId,
  workspaceStatus,
} from "../stores/chat-store";
import type { PermissionMode } from "../stores/chat-store";
import { permissionQueue } from "../stores/notification-queue-store";
import { MessageTimeline } from "./message-timeline";

const THINKING_CONFIG_IDS = new Set(["thinking", "thought_level"]);

const findAll = (
  configOptions: readonly ConfigOptionDto[],
  id: string
): ConfigOptionDto | undefined =>
  configOptions.find((option) => option.id === id);

const HARNESS_LABELS: Record<string, string> = {
  antigravity: "Antigravity",
  "vibe-acp": "Mistral Vibe",
};

const ROLE_SHORT_LABELS: Record<ProfileRoleId, string> = {
  build: "Build",
  plan: "Plan",
  verify: "Adversarial Review",
  specify: "Specify",
};

const currentWorkspaceRoleId = (): ProfileRoleId => {
  const current = activeWorkspace();
  if (current?.type === "mission") {
    if (current.mission.phase === "specify") {
      return "specify";
    }
    if (current.mission.phase === "build") {
      return "build";
    }
    if (current.mission.phase === "verify") {
      return "verify";
    }
  }
  return "plan";
};

const formatRoleSummary = (
  harnessId: string,
  modelId: string | null,
  thinkingLevel: string | null
): string => {
  const harness = HARNESS_LABELS[harnessId] ?? harnessId;
  const model = modelId ?? HARNESS_DEFAULT_LABEL;
  return thinkingLevel === null
    ? `${harness} · ${model}`
    : `${harness} · ${model} · ${thinkingLevel}`;
};

/** Queued-prompt action label and tooltip for the active harness. */
const steerAction = (
  steers: boolean,
  isHead: boolean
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
 * Active **Profile** selector with a detailed 4-phase matrix popover.
 * Switching Profiles updates all phases; `Reset` restores Profile defaults
 * if a workspace has drifted via an external override.
 */
const ProfileChip = () => {
  const [open, setOpen] = createSignal(false);

  const label = () =>
    activeProfile()?.name ?? profileList()[0]?.name ?? "Profile";
  const currentRole = () => currentWorkspaceRoleId();

  return (
    <div class="flex items-center gap-1">
      <Popover open={open()}>
        <button
          aria-expanded={open() ? "true" : "false"}
          aria-label="Select profile"
          class={cn(
            "inline-flex h-[26px] cursor-pointer items-center gap-1.5 rounded-md px-2 text-[11.5px] font-medium transition-colors",
            open()
              ? "bg-accent text-foreground"
              : "text-muted-foreground hover:bg-accent hover:text-foreground"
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
          class="absolute right-0 bottom-[calc(100%+8px)] z-30 w-[410px] max-w-[calc(100vw-48px)] overflow-hidden p-0"
          open={open()}
          side="top"
        >
          <div class="border-border flex items-center justify-between border-b px-3 py-2">
            <span class="text-muted-foreground text-[10.5px] font-semibold tracking-wider uppercase">
              Agent Profiles
            </span>
            <span class="text-muted-foreground text-[10.5px]">
              Active phase: {ROLE_SHORT_LABELS[currentRole()]}
            </span>
          </div>
          <div class="flex max-h-80 flex-col gap-1.5 overflow-y-auto p-1.5">
            <For each={profileList()}>
              {(profile) => {
                const isSelected = () => profile.id === activeProfileId();
                return (
                  <button
                    aria-label={profile.name}
                    class={cn(
                      "flex w-full cursor-pointer flex-col gap-1.5 rounded-lg border px-2.5 py-2 text-left transition-colors",
                      isSelected()
                        ? "border-primary/40 bg-primary/10 text-foreground"
                        : "text-muted-foreground hover:bg-accent/60 hover:text-foreground border-transparent"
                    )}
                    data-testid={`profile-option-${profile.id}`}
                    onClick={() => {
                      void selectActiveProfile(profile.id);
                      setOpen(false);
                    }}
                    type="button"
                  >
                    <div class="flex items-center justify-between gap-2">
                      <span class="text-foreground text-xs font-semibold">
                        {profile.name}
                      </span>
                      <Show when={isSelected()}>
                        <span aria-hidden="true" class="text-primary shrink-0">
                          <FiCheck size={13} />
                        </span>
                      </Show>
                    </div>
                    <div class="grid grid-cols-2 gap-x-2 gap-y-1">
                      <For each={PROFILE_ROLE_IDS}>
                        {(roleId) => {
                          const role = () =>
                            roleConfigOf(profile.roles, roleId);
                          const isCurrent = () => currentRole() === roleId;
                          return (
                            <div
                              class={cn(
                                "flex min-w-0 items-center gap-1.5 rounded px-1.5 py-0.5 text-[10.5px]",
                                isCurrent()
                                  ? "text-foreground bg-white/6"
                                  : "text-muted-foreground"
                              )}
                            >
                              <span
                                class={cn(
                                  "w-11 shrink-0 text-[9.5px] font-medium tracking-wider uppercase",
                                  isCurrent()
                                    ? "text-primary"
                                    : "text-muted-foreground/75"
                                )}
                              >
                                {ROLE_SHORT_LABELS[roleId]}
                              </span>
                              <span class="min-w-0 truncate">
                                {formatRoleSummary(
                                  role().harnessId,
                                  role().modelId,
                                  role().thinkingLevel
                                )}
                              </span>
                            </div>
                          );
                        }}
                      </For>
                    </div>
                  </button>
                );
              }}
            </For>
          </div>
          <div class="border-border flex items-center justify-between border-t bg-black/20 px-3 py-1.5 text-[10.5px]">
            <span class="text-muted-foreground">
              Model &amp; thinking follow active phase
            </span>
            <button
              class="text-muted-foreground hover:text-foreground cursor-pointer rounded px-1.5 py-0.5 transition-colors"
              onClick={() => {
                setOpen(false);
                if (typeof window !== "undefined") {
                  window.location.hash = "#/settings";
                }
              }}
              type="button"
            >
              Manage in Settings →
            </button>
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

/**
 * Read-only status pill reflecting the resolved Harness, Model, and Thinking
 * level for the active workspace phase.
 */
const ActiveAgentStatus = () => {
  const harnessLabel = createMemo(() => {
    const id = workspaceHarnessId();
    const known = harnesses().find((entry) => entry.id === id);
    return HARNESS_LABELS[id] ?? known?.label ?? id;
  });

  const modelLabel = createMemo(() => {
    const config = workspaceConfig();
    if (config !== undefined) {
      const selected = config.selected.modelId;
      const choice = findAll(config.configOptions, "model")?.options.find(
        (c) => c.value === selected
      );
      if (choice?.name !== undefined) {
        return choice.name;
      }
      if (selected !== undefined) {
        return selected;
      }
    }
    const profile = activeProfile();
    if (profile !== undefined) {
      const role = roleConfigOf(profile.roles, currentWorkspaceRoleId());
      return role.modelId ?? undefined;
    }
    return;
  });

  const thinkingLabel = createMemo(() => {
    const config = workspaceConfig();
    if (config !== undefined) {
      const selected = config.selected.thinkingLevel;
      const option = config.configOptions.find((o) =>
        THINKING_CONFIG_IDS.has(o.id)
      );
      const choice = option?.options.find((c) => c.value === selected);
      if (choice?.name !== undefined) {
        return choice.name;
      }
      if (selected !== undefined) {
        return selected;
      }
    }
    const profile = activeProfile();
    if (profile !== undefined) {
      const role = roleConfigOf(profile.roles, currentWorkspaceRoleId());
      return role.thinkingLevel ?? undefined;
    }
    return;
  });

  return (
    <div
      class="text-foreground/90 inline-flex h-[26px] items-center gap-1.5 rounded-md border border-white/8 bg-white/4 px-2 text-[11.5px] select-none"
      data-testid="active-agent-status"
      title="Resolved from active Profile for current phase"
    >
      <span class="max-w-[170px] truncate font-medium">
        {modelLabel() === undefined
          ? harnessLabel()
          : `${harnessLabel()} ${modelLabel()}`}
      </span>
      <Show when={thinkingLabel()}>
        {(level) => <span class="text-muted-foreground">{level()}</span>}
      </Show>
    </div>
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

  const activeOption = () =>
    PERMISSION_OPTIONS.find((opt) => opt.id === permissionMode()) ??
    PERMISSION_OPTIONS[1];

  return (
    <Popover open={open()}>
      <button
        aria-expanded={open() ? "true" : "false"}
        aria-label="Permission mode"
        class={cn(
          "hover:bg-accent inline-flex h-[26px] cursor-pointer items-center gap-1.5 rounded-md bg-transparent px-2 text-[11.5px] font-medium transition-colors",
          permissionMode() === "full_access"
            ? "text-amber-400"
            : "text-muted-foreground hover:text-foreground"
        )}
        onClick={() => setOpen((prev) => !prev)}
        title={`Permission mode · ${activeOption().label}`}
        type="button"
      >
        {renderIcon(permissionMode())}
        <span>{activeOption().label}</span>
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
                data-steer-mode={
                  steerAction(promptSteers(), index() === 0).mode
                }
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
  let textareaRef: HTMLTextAreaElement | undefined;

  const resizeTextarea = (): void => {
    if (textareaRef === undefined) {
      return;
    }
    textareaRef.style.height = "auto";
    textareaRef.style.height = `${Math.min(textareaRef.scrollHeight, 160)}px`;
  };

  // The pill and the phase status read the SQLite-backed catalog; both calls
  // degrade to the cached store state when the runtime is offline.
  onSettled(() => {
    void refreshProfiles();
    void refreshProfileCatalog();
    resizeTextarea();
  });

  createEffect(draft, () => {
    resizeTextarea();
  });

  const updateDraft = (value: string): void => {
    setDraft(value);
    persistDraft(activeContextKey(), value);
    resizeTextarea();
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
    <div class="px-6 pt-1 pb-4">
      <QueuedPrompts onEdit={updateDraft} />
      <div class="bg-background/70 focus-within:border-muted-foreground/60 mx-auto mt-1.5 flex max-w-[720px] flex-col gap-2.5 rounded-2xl border border-white/10 px-3.5 pt-3 pb-2.5 shadow-[0_12px_32px_rgba(0,0,0,0.45)] backdrop-blur-xl transition-colors">
        <textarea
          aria-label="Chat input"
          class="text-foreground placeholder:text-muted-foreground max-h-[160px] min-h-[22px] w-full resize-none overflow-y-auto border-none bg-transparent text-[13.5px] leading-relaxed outline-none"
          data-testid="chat-input"
          onInput={(event) => updateDraft(event.currentTarget.value)}
          onKeyDown={handleKeyDown}
          placeholder="Ask anything, @ to mention files, / for commands"
          ref={(el) => {
            textareaRef = el;
          }}
          rows="1"
          value={draft()}
        />
        <div class="flex items-center justify-between gap-2">
          <div class="flex items-center gap-1">
            <button
              aria-label="Attach"
              class="text-muted-foreground hover:bg-accent hover:text-foreground inline-flex h-[26px] w-[26px] cursor-pointer items-center justify-center rounded-md bg-transparent transition-colors"
              title="Attach"
              type="button"
            >
              <FiPaperclip size={14} />
            </button>
            <PermissionSelector />
          </div>
          <div class="flex items-center gap-1.5">
            <ProfileChip />
            <span
              aria-hidden="true"
              class="bg-muted-foreground/40 h-[3px] w-[3px] rounded-full"
            />
            <ActiveAgentStatus />
            <Show
              fallback={
                <button
                  aria-label="Send message"
                  class="bg-primary hover:not-disabled:bg-primary/90 disabled:bg-secondary disabled:text-muted-foreground ml-0.5 inline-flex h-[26px] w-[26px] cursor-pointer items-center justify-center rounded-full text-sm text-white disabled:cursor-default"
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
                class="ml-0.5 inline-flex h-[26px] w-[26px] cursor-pointer items-center justify-center rounded-full bg-red-500 text-[11px] text-white hover:not-disabled:bg-red-400"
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
                <Show when={perm.warning}>
                  {(warning) => (
                    <div class="w-full">
                      <SecurityWarning warning={warning()} />
                    </div>
                  )}
                </Show>
                <div class="flex shrink-0 items-center gap-1.5">
                  <button
                    class="cursor-pointer rounded bg-zinc-100 px-2.5 py-1 font-medium text-zinc-900 hover:bg-zinc-200"
                    onClick={() =>
                      replyPermission(perm, perm.approveOptionId)
                    }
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
            <span class="text-foreground font-medium">
              Sign in with agy --login
            </span>
            <span class="text-muted-foreground truncate">
              Antigravity needs your host Google credentials before it can run
              turns.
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
  <div class="relative flex h-full min-h-0 flex-col">
    <div class="relative min-h-0 flex-1">
      <MessageTimeline
        class="h-full px-6 pt-7 pb-36"
        footer={<OrchestratorDag />}
        sessionId={activeContextKey()}
        turns={() => activeSessionStore.store.turns}
      />
      <div class="from-background/85 via-background/35 pointer-events-none absolute inset-x-0 bottom-0 z-20 flex flex-col bg-gradient-to-t to-transparent pt-6">
        <div class="pointer-events-auto">
          <OnboardingCard />
          <SignInBanner />
          <ActivePermissionBanner />
          <Composer />
        </div>
      </div>
    </div>
  </div>
);
