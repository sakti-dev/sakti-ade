import type {
  AcpRegistryAgentDto,
  HarnessAvailabilityDto,
  ProfileDto,
  ProfileRoleConfig,
  ProfileRoleId,
} from "@sakti-code/server";
import { useNavigate } from "@solidjs/router";
import { FiArrowLeft } from "solid-icons/fi";
import { For, Show, createSignal, onSettled } from "solid-js";

import {
  HARNESS_DEFAULT_LABEL,
  PROFILE_ROLE_IDS,
  PROFILE_ROLE_LABELS,
  activeProfileId,
  createProfile,
  defaultProfileRoles,
  deleteProfile,
  harnessCatalog,
  installProvider,
  installingHarnesses,
  loadRegistryAgents,
  modelChoices,
  profileList,
  providerActionError,
  refreshHarnessCatalog,
  refreshModels,
  refreshProfiles,
  registerProvider,
  registryAgents,
  registryLoading,
  registryQuery,
  roleConfigOf,
  saveBinaryPath,
  selectActiveProfile,
  setRegistryQuery,
  thinkingChoices,
  uninstallProvider,
  unregisterProvider,
  updateProfileRole,
  verifyProvider,
  verifyResultsByHarness,
  verifyingHarnesses,
} from "../stores/profiles-store";
import {
  MEMORY_MODES,
  MEMORY_MODE_AVAILABLE,
  MEMORY_MODE_LABELS,
  THEME_MODES,
  THEME_MODE_LABELS,
  memoryMode,
  setMemoryMode,
  setThemeMode,
  themeMode,
} from "../stores/settings-store";
import type { MemoryMode, ThemeMode } from "../stores/settings-store";

/**
 * Dedicated `#/settings` page (Ticket 06): **General**, **Profiles**, and
 * **Providers** tabs backed by SQLite, replacing the cramped header popover.
 */

type SettingsTab = "general" | "profiles" | "providers";

const TABS: readonly { id: SettingsTab; label: string }[] = [
  { id: "general", label: "General" },
  { id: "profiles", label: "Profiles" },
  { id: "providers", label: "Providers" },
];

const sectionTitle = (text: string) => (
  <h2 class="text-foreground text-[13px] font-semibold">{text}</h2>
);

const sectionHint = (text: string) => (
  <p class="text-muted-foreground mt-1 text-[11.5px] leading-4">{text}</p>
);

const SegmentedPicker = <T extends string>(props: {
  readonly label: string;
  readonly value: T;
  readonly options: readonly { readonly value: T; readonly label: string }[];
  readonly onChange: (value: T) => void;
}) => (
  <fieldset class="mt-2">
    <legend class="sr-only">{props.label}</legend>
    <div class="border-border bg-background inline-flex gap-1 rounded-md border p-1">
      <For each={props.options}>
        {(option) => {
          const isChecked = () => props.value === option.value;
          return (
            <label
              class={`cursor-pointer rounded-sm px-3 py-1 text-[11.5px] font-medium transition-colors ${
                isChecked()
                  ? "bg-secondary text-foreground"
                  : "text-muted-foreground hover:bg-accent hover:text-foreground"
              }`}
            >
              <input
                checked={isChecked()}
                class="sr-only"
                name={props.label}
                onChange={() => props.onChange(option.value)}
                type="radio"
                value={option.value}
              />
              {option.label}
            </label>
          );
        }}
      </For>
    </div>
  </fieldset>
);

const GeneralSection = () => (
  <section aria-label="General settings" class="max-w-[560px]">
    {sectionTitle("Appearance")}
    {sectionHint("Theme applies to every workspace and the settings page.")}
    <SegmentedPicker
      label="Theme"
      onChange={(value: ThemeMode) => setThemeMode(value)}
      options={THEME_MODES.map((mode) => ({
        label: THEME_MODE_LABELS[mode],
        value: mode,
      }))}
      value={themeMode()}
    />

    <div class="border-border mt-6 border-t pt-5">
      {sectionTitle("Memory")}
      {sectionHint(
        "Standard Memory reads live ACP usage and SQLite history. Observational Memory ships after v1."
      )}
      <fieldset class="mt-2">
        <legend class="sr-only">Memory mode</legend>
        <div class="flex flex-col gap-1.5">
          <For each={MEMORY_MODES}>
            {(mode: MemoryMode) => {
              const available = () => MEMORY_MODE_AVAILABLE[mode];
              const isChecked = () => memoryMode() === mode;
              return (
                <label
                  class={`border-border bg-background flex items-center justify-between gap-3 rounded-md border px-3 py-2 text-[12px] transition-colors ${
                    available()
                      ? "hover:bg-accent cursor-pointer"
                      : "cursor-default opacity-60"
                  } ${isChecked() ? "border-muted-foreground/50" : ""}`}
                >
                  <span class="flex items-center gap-2">
                    <input
                      aria-label={MEMORY_MODE_LABELS[mode]}
                      checked={isChecked()}
                      class="accent-primary"
                      disabled={!available()}
                      name="memory-mode"
                      onChange={() => {
                        // Runtime is locked to Standard Memory until the
                        // observational pipeline ships.
                        if (!available()) {
                          return;
                        }
                        setMemoryMode(mode);
                      }}
                      type="radio"
                      value={mode}
                    />
                    <span class="text-foreground font-medium">
                      {MEMORY_MODE_LABELS[mode]}
                    </span>
                  </span>
                  <Show when={!available()}>
                    <span
                      class="border-border text-muted-foreground rounded-full border px-1.5 py-0.5 text-[10px] font-semibold tracking-wide"
                      data-testid={`soon-${mode}`}
                    >
                      Soon
                    </span>
                  </Show>
                </label>
              );
            }}
          </For>
        </div>
      </fieldset>
    </div>
  </section>
);

const harnessLabel = (harnessId: string): string =>
  harnessCatalog().find((entry) => entry.id === harnessId)?.label ?? harnessId;

const ROLE_SELECT_CLASS =
  "border-border bg-background text-foreground h-7 rounded-md border px-1.5 text-[11.5px]";

const RoleRow = (props: {
  readonly profile: ProfileDto;
  readonly roleId: ProfileRoleId;
}) => {
  const inherited = () =>
    props.roleId === "specify" && props.profile.roles.specify === null;
  const config = (): ProfileRoleConfig =>
    roleConfigOf(props.profile.roles, props.roleId);
  const apply = (next: ProfileRoleConfig | null): void => {
    void updateProfileRole(props.profile.id, props.roleId, next);
  };

  return (
    <div
      class="border-border grid grid-cols-[110px_1fr_1fr_1fr] items-center gap-2 border-t px-2 py-1.5"
      data-testid={`role-row-${props.roleId}`}
    >
      <div class="flex items-center gap-1.5">
        <span class="text-foreground text-[11.5px] font-medium">
          {PROFILE_ROLE_LABELS[props.roleId]}
        </span>
        <Show when={inherited()}>
          <span class="text-muted-foreground text-[10px]">(inherits Plan)</span>
        </Show>
      </div>

      <select
        aria-label={`${PROFILE_ROLE_LABELS[props.roleId]} harness`}
        class={ROLE_SELECT_CLASS}
        onChange={(event) => {
          const harnessId = event.currentTarget.value;
          if (props.roleId === "specify" && harnessId === "") {
            apply(null);
            return;
          }
          const current = config();
          if (harnessId !== current.harnessId) {
            apply({ harnessId, modelId: null, thinkingLevel: null });
            return;
          }
          apply({ ...current, harnessId });
        }}
        value={inherited() ? "" : config().harnessId}
      >
        <Show when={props.roleId === "specify"}>
          <option value="">Inherit Plan</option>
        </Show>
        <For each={harnessCatalog()}>
          {(entry) => <option value={entry.id}>{entry.label}</option>}
        </For>
        <Show when={harnessCatalog().length === 0}>
          <option value={config().harnessId}>
            {harnessLabel(config().harnessId)}
          </option>
        </Show>
      </select>

      <select
        aria-label={`${PROFILE_ROLE_LABELS[props.roleId]} model`}
        class={ROLE_SELECT_CLASS}
        disabled={inherited()}
        onChange={(event) => {
          const value = event.currentTarget.value;
          apply({ ...config(), modelId: value === "" ? null : value });
        }}
        value={config().modelId ?? ""}
      >
        <option value="">{HARNESS_DEFAULT_LABEL}</option>
        <For each={modelChoices(config().harnessId)}>
          {(choice) => <option value={choice.value}>{choice.name}</option>}
        </For>
      </select>

      <select
        aria-label={`${PROFILE_ROLE_LABELS[props.roleId]} thinking`}
        class={ROLE_SELECT_CLASS}
        disabled={inherited()}
        onChange={(event) => {
          const value = event.currentTarget.value;
          apply({ ...config(), thinkingLevel: value === "" ? null : value });
        }}
        value={config().thinkingLevel ?? ""}
      >
        <option value="">{HARNESS_DEFAULT_LABEL}</option>
        <For each={thinkingChoices(config().harnessId, config().modelId)}>
          {(level) => <option value={level}>{level}</option>}
        </For>
      </select>
    </div>
  );
};

const ProfileRow = (props: { readonly profile: ProfileDto }) => {
  const isActive = () => activeProfileId() === props.profile.id;
  return (
    <div
      class={`flex items-center justify-between gap-2 rounded-md border px-2.5 py-1.5 ${
        isActive()
          ? "border-muted-foreground/50 bg-accent"
          : "border-border bg-background"
      }`}
    >
      <button
        aria-pressed={isActive() ? "true" : "false"}
        class="flex min-w-0 flex-1 cursor-pointer items-center gap-2 text-left"
        data-testid={`profile-select-${props.profile.id}`}
        onClick={() => {
          void selectActiveProfile(props.profile.id);
        }}
        type="button"
      >
        <span class="text-foreground truncate text-[12px] font-medium">
          {props.profile.name}
        </span>
        <Show when={props.profile.isBuiltin}>
          <span class="border-border text-muted-foreground rounded-full border px-1.5 py-0.5 text-[9.5px] font-semibold tracking-wide uppercase">
            Preset
          </span>
        </Show>
        <Show when={isActive()}>
          <span class="text-muted-foreground text-[10px]">Active</span>
        </Show>
      </button>
      <button
        aria-label={`Delete ${props.profile.name}`}
        class="text-muted-foreground hover:bg-secondary hover:text-foreground cursor-pointer rounded px-1.5 py-0.5 text-[10.5px] transition-colors"
        onClick={() => {
          void deleteProfile(props.profile.id);
        }}
        type="button"
      >
        Delete
      </button>
    </div>
  );
};

const ProfilesSection = () => {
  const [name, setName] = createSignal("");
  const selected = () =>
    profileList().find((profile) => profile.id === activeProfileId()) ??
    profileList()[0];

  return (
    <section aria-label="Profiles settings" class="max-w-[880px]">
      {sectionTitle("Profiles")}
      {sectionHint(
        "A Profile assigns a harness, model, and thinking level to each role. Workspaces follow the active Profile until you change the composer."
      )}

      <div class="mt-3 flex flex-col gap-1.5">
        <For each={profileList()}>
          {(profile) => <ProfileRow profile={profile} />}
        </For>
      </div>

      <form
        class="mt-2.5 flex items-center gap-1.5"
        onSubmit={(event) => {
          event.preventDefault();
          const label = name().trim().length > 0 ? name() : "New Profile";
          void createProfile(label, defaultProfileRoles()).then(() => {
            setName("");
          });
        }}
      >
        <input
          aria-label="New profile name"
          class="border-border bg-background text-foreground h-7 w-[220px] rounded-md border px-2 text-[11.5px]"
          onInput={(event) => setName(event.currentTarget.value)}
          placeholder="New profile name"
          value={name()}
        />
        <button
          class="border-border bg-background text-foreground hover:bg-secondary h-7 cursor-pointer rounded-md border px-2 text-[11.5px] font-medium"
          type="submit"
        >
          Create
        </button>
        <button
          class="border-border bg-background text-foreground hover:bg-secondary h-7 cursor-pointer rounded-md border px-2 text-[11.5px] font-medium"
          onClick={() => {
            const current = selected();
            if (current !== undefined) {
              void createProfile(`${current.name} copy`, current.roles);
            }
          }}
          type="button"
        >
          Duplicate
        </button>
      </form>

      <Show when={selected()}>
        {(profile) => (
          <div class="border-border bg-muted mt-5 rounded-lg border">
            <div class="flex items-center justify-between px-2 py-2">
              <span class="text-foreground text-[11.5px] font-semibold">
                {profile().name} · role matrix
              </span>
              <span class="text-muted-foreground text-[10.5px]">
                Unprobed roles fall back to {HARNESS_DEFAULT_LABEL}
              </span>
            </div>
            <div class="text-muted-foreground grid grid-cols-[110px_1fr_1fr_1fr] gap-2 px-2 pb-1.5 text-[10px] font-medium tracking-wider uppercase">
              <span>Role</span>
              <span>Harness</span>
              <span>Model</span>
              <span>Thinking</span>
            </div>
            <For each={PROFILE_ROLE_IDS}>
              {(roleId) => <RoleRow profile={profile()} roleId={roleId} />}
            </For>
          </div>
        )}
      </Show>
    </section>
  );
};

const providerStatus = (
  entry: HarnessAvailabilityDto
): { readonly label: string; readonly tone: "ok" | "muted" } => {
  if (entry.installState === "installing") {
    return { label: "Installing…", tone: "muted" };
  }
  if (entry.signInRequired) {
    return { label: "Sign in required", tone: "muted" };
  }
  if (!entry.available) {
    return { label: "Not installed", tone: "muted" };
  }
  if (entry.activeSource === "override") {
    return { label: "Available (Override)", tone: "ok" };
  }
  if (entry.activeSource === "managed") {
    return { label: "Available (Managed)", tone: "ok" };
  }
  return { label: "Available (PATH)", tone: "ok" };
};

const ACTION_BUTTON_CLASS =
  "border-border bg-background text-foreground hover:bg-secondary h-7 cursor-pointer rounded-md border px-2 text-[11.5px] font-medium transition-colors";

const PILL_CLASS =
  "rounded-full border px-1.5 py-0.5 text-[10px] font-semibold whitespace-nowrap";

/** Collapsible list of PATH candidates that failed or were blocked. */
const ProviderDiagnostics = (props: {
  readonly entry: HarnessAvailabilityDto;
}) => (
  <Show when={(props.entry.skippedCandidates?.length ?? 0) > 0}>
    <details
      class="mt-1.5"
      data-testid={`provider-diagnostics-${props.entry.id}`}
    >
      <summary class="text-muted-foreground cursor-pointer text-[11px] font-medium">
        Candidate diagnostics
      </summary>
      <ul class="border-border mt-1 flex flex-col gap-1 border-l pl-2">
        <For each={props.entry.skippedCandidates}>
          {(candidate) => (
            <li class="text-[10.5px] leading-4">
              <span class="text-muted-foreground font-mono">
                {candidate.path}
              </span>
              <span class="text-muted-foreground"> — {candidate.reason}</span>
              <Show when={candidate.blocked}>
                <span
                  class="text-warning font-semibold"
                  data-testid={`provider-candidate-blocked-${props.entry.id}`}
                >
                  {" "}
                  (blocked)
                </span>
              </Show>
            </li>
          )}
        </For>
      </ul>
    </details>
  </Show>
);

/** Install / Reinstall / Uninstall / Verify Connection buttons. */
const ProviderActions = (props: { readonly entry: HarnessAvailabilityDto }) => {
  const installState = () => props.entry.installState ?? "not_applicable";
  const isBusy = () =>
    installingHarnesses().includes(props.entry.id) ||
    installState() === "installing";
  const isManagedInstalled = () =>
    (props.entry.managedBinaryPath ?? null) !== null ||
    installState() === "installed";
  const showInstall = () =>
    props.entry.installable === true &&
    installState() !== "installed" &&
    installState() !== "installing";

  return (
    <div class="mt-2 flex flex-wrap items-center gap-1.5">
      <Show when={showInstall()}>
        <button
          aria-label={`Install ${props.entry.label}`}
          class={ACTION_BUTTON_CLASS}
          disabled={isBusy()}
          onClick={() => {
            void installProvider(props.entry.id);
          }}
          type="button"
        >
          Install
        </button>
      </Show>
      <Show when={isManagedInstalled()}>
        <Show when={props.entry.installable === true}>
          <button
            aria-label={`Reinstall ${props.entry.label}`}
            class={ACTION_BUTTON_CLASS}
            disabled={isBusy()}
            onClick={() => {
              void installProvider(props.entry.id);
            }}
            type="button"
          >
            Reinstall
          </button>
        </Show>
        <button
          aria-label={`Uninstall ${props.entry.label}`}
          class={ACTION_BUTTON_CLASS}
          disabled={isBusy()}
          onClick={() => {
            void uninstallProvider(props.entry.id);
          }}
          type="button"
        >
          Uninstall
        </button>
      </Show>
      <button
        aria-label={`Verify ${props.entry.label} connection`}
        class={ACTION_BUTTON_CLASS}
        disabled={verifyingHarnesses().includes(props.entry.id)}
        onClick={() => {
          void verifyProvider(props.entry.id);
        }}
        type="button"
      >
        {verifyingHarnesses().includes(props.entry.id)
          ? "Verifying…"
          : "Verify Connection"}
      </button>
    </div>
  );
};

/** Last `POST /harnesses/:id/verify` outcome for this provider. */
const ProviderVerifyStatus = (props: {
  readonly entry: HarnessAvailabilityDto;
}) => (
  <Show when={verifyResultsByHarness()[props.entry.id]} keyed>
    {(result) => (
      <p
        class={`mt-1.5 text-[11px] ${result.ok ? "text-success" : "text-destructive"}`}
        data-testid={`provider-verify-${props.entry.id}`}
      >
        {result.ok
          ? `Verified — ${result.binaryPath ?? "connection ok"}`
          : `Verify failed — ${result.reason ?? "unknown reason"}`}
      </p>
    )}
  </Show>
);

const ProviderCard = (props: { readonly entry: HarnessAvailabilityDto }) => {
  const [path, setPath] = createSignal(
    props.entry.binaryPathOverride ?? props.entry.binaryPath ?? ""
  );
  const status = () => providerStatus(props.entry);
  const isRemovable = () =>
    props.entry.source === "registry" || props.entry.source === "custom";
  const modelCount = () =>
    props.entry.configOptions.find((option) => option.id === "model")?.options
      .length ?? 0;

  return (
    <div
      aria-label={props.entry.label}
      class="border-border bg-muted rounded-lg border p-3"
      data-testid={`provider-card-${props.entry.id}`}
    >
      <div class="flex items-center justify-between gap-2">
        <div class="flex min-w-0 items-center gap-2">
          <span class="text-foreground truncate text-[12.5px] font-semibold">
            {props.entry.label}
          </span>
          <span
            class={`${PILL_CLASS} ${
              status().tone === "ok"
                ? "border-success/40 text-success"
                : "border-border text-muted-foreground"
            }`}
          >
            {status().label}
          </span>
          <Show when={props.entry.verified}>
            <span
              class={`${PILL_CLASS} border-success/40 text-success`}
              data-testid={`provider-verified-${props.entry.id}`}
            >
              Verified
            </span>
          </Show>
          <Show when={props.entry.detectedVersion}>
            {(version) => (
              <span class="text-muted-foreground font-mono text-[10.5px]">
                v{version()}
              </span>
            )}
          </Show>
        </div>
        <span class="text-muted-foreground font-mono text-[10.5px]">
          {props.entry.command}
        </span>
      </div>

      <div class="text-muted-foreground mt-1.5 font-mono text-[10.5px]">
        {props.entry.binaryPath ?? "No binary resolved"}
      </div>

      <Show when={props.entry.reason}>
        <p class="text-warning mt-1 text-[11px] leading-4">
          {props.entry.reason}
        </p>
      </Show>

      <Show when={props.entry.managedBinaryPath}>
        {(managed) => (
          <p class="text-muted-foreground mt-1 font-mono text-[10.5px]">
            Managed binary: {managed()}
            <Show when={props.entry.managedVersion}>
              {(version) => <span> (v{version()})</span>}
            </Show>
          </p>
        )}
      </Show>

      <ProviderDiagnostics entry={props.entry} />

      <Show when={props.entry.installError}>
        {(error) => (
          <p class="text-destructive mt-1.5 text-[11px]" role="alert">
            {error()}
          </p>
        )}
      </Show>

      <ProviderActions entry={props.entry} />

      <div class="mt-2 flex items-center gap-1.5">
        <input
          aria-label={`${props.entry.label} binary path`}
          class="border-border bg-background text-foreground h-7 flex-1 rounded-md border px-2 font-mono text-[11px]"
          onInput={(event) => setPath(event.currentTarget.value)}
          placeholder="Binary path override (blank uses PATH discovery)"
          value={path()}
        />
        <button
          aria-label={`Save ${props.entry.label} binary path`}
          class={ACTION_BUTTON_CLASS}
          onClick={() => {
            const trimmed = path().trim();
            void saveBinaryPath(
              props.entry.id,
              trimmed.length === 0 ? null : trimmed
            );
          }}
          type="button"
        >
          Save
        </button>
        <button
          aria-label={`Refresh models for ${props.entry.label}`}
          class={ACTION_BUTTON_CLASS}
          onClick={() => {
            void refreshModels(props.entry.id);
          }}
          title="Runs initialize + an ephemeral session/new in a temp dir"
          type="button"
        >
          Refresh Models
        </button>
        <Show when={isRemovable()}>
          <button
            aria-label={`Remove ${props.entry.label}`}
            class="border-border bg-background text-destructive hover:bg-secondary h-7 cursor-pointer rounded-md border px-2 text-[11.5px] font-medium transition-colors"
            onClick={() => {
              void unregisterProvider(props.entry.id);
            }}
            type="button"
          >
            Remove
          </button>
        </Show>
      </div>

      <ProviderVerifyStatus entry={props.entry} />

      <div class="text-muted-foreground mt-1.5 text-[10.5px]">
        {modelCount() === 0
          ? "No models discovered yet — session cache fills this in."
          : `${modelCount()} models discovered`}
      </div>
    </div>
  );
};

const RegistryAgentRow = (props: { readonly agent: AcpRegistryAgentDto }) => (
  <li class="border-border bg-background flex items-center justify-between gap-2 rounded-md border px-2.5 py-1.5">
    <div class="min-w-0">
      <div class="flex items-center gap-1.5">
        <span class="text-foreground truncate text-[12px] font-medium">
          {props.agent.name}
        </span>
        <span
          class={`${PILL_CLASS} ${
            props.agent.verified
              ? "border-success/40 text-success"
              : "border-warning/40 text-warning"
          }`}
        >
          {props.agent.verified ? "Verified" : "Experimental"}
        </span>
        <span class="border-border text-muted-foreground rounded-full border px-1.5 py-0.5 text-[10px] font-semibold">
          {props.agent.distribution}
        </span>
        <span class="text-muted-foreground font-mono text-[10px]">
          v{props.agent.version}
        </span>
      </div>
      <p class="text-muted-foreground mt-0.5 truncate text-[10.5px]">
        {props.agent.description}
      </p>
    </div>
    <button
      aria-label={`Register ${props.agent.name}`}
      class={ACTION_BUTTON_CLASS}
      disabled={props.agent.registered}
      onClick={() => {
        void registerProvider({
          registryAgentId: props.agent.id,
          source: "registry",
        });
      }}
      type="button"
    >
      {props.agent.registered ? "Registered" : "Register"}
    </button>
  </li>
);

const CUSTOM_INPUT_CLASS =
  "border-border bg-background text-foreground h-7 w-full rounded-md border px-2 text-[11.5px]";

const CustomCommandForm = () => {
  const [id, setId] = createSignal("");
  const [label, setLabel] = createSignal("");
  const [command, setCommand] = createSignal("");
  const [args, setArgs] = createSignal("");

  const submit = (event: SubmitEvent): void => {
    event.preventDefault();
    const trimmedId = id().trim();
    if (trimmedId.length === 0) {
      return;
    }
    const trimmedArgs = args().trim();
    void registerProvider({
      args: trimmedArgs.length === 0 ? [] : trimmedArgs.split(/\s+/u),
      command: command().trim(),
      id: trimmedId,
      label: label().trim().length > 0 ? label().trim() : trimmedId,
      source: "custom",
    });
  };

  return (
    <form
      class="border-border bg-background mt-2 rounded-md border p-2.5"
      onSubmit={submit}
    >
      <div class="grid grid-cols-2 gap-2">
        <label class="flex flex-col gap-1 text-[10.5px] font-medium">
          Provider id
          <input
            aria-label="Custom provider id"
            class={CUSTOM_INPUT_CLASS}
            onInput={(event) => setId(event.currentTarget.value)}
            placeholder="my-agent"
            value={id()}
          />
        </label>
        <label class="flex flex-col gap-1 text-[10.5px] font-medium">
          Label
          <input
            aria-label="Custom provider label"
            class={CUSTOM_INPUT_CLASS}
            onInput={(event) => setLabel(event.currentTarget.value)}
            placeholder="My Agent"
            value={label()}
          />
        </label>
        <label class="col-span-2 flex flex-col gap-1 text-[10.5px] font-medium">
          Command
          <input
            aria-label="Custom provider command"
            class={CUSTOM_INPUT_CLASS}
            onInput={(event) => setCommand(event.currentTarget.value)}
            placeholder="npx -y my-agent-acp"
            value={command()}
          />
        </label>
        <label class="col-span-2 flex flex-col gap-1 text-[10.5px] font-medium">
          Arguments (space-separated)
          <input
            aria-label="Custom provider arguments"
            class={CUSTOM_INPUT_CLASS}
            onInput={(event) => setArgs(event.currentTarget.value)}
            placeholder="--acp --verbose"
            value={args()}
          />
        </label>
      </div>
      <button class={`${ACTION_BUTTON_CLASS} mt-2`} type="submit">
        Register custom provider
      </button>
    </form>
  );
};

const AddAcpClientPanel = () => {
  const [showCustom, setShowCustom] = createSignal(false);

  return (
    <div class="border-border bg-muted mt-5 rounded-lg border p-3">
      {sectionTitle("Add ACP Client")}
      <p class="text-muted-foreground mt-1 text-[11.5px] leading-4">
        Browse the ACP Registry for clients to register, or register a custom
        ACP command. Registered providers become available to Profiles.
      </p>

      <div class="mt-2.5 flex items-center gap-1.5">
        <input
          aria-label="Registry search"
          class="border-border bg-background text-foreground h-7 w-[220px] rounded-md border px-2 text-[11.5px]"
          onInput={(event) => setRegistryQuery(event.currentTarget.value)}
          placeholder="Search registry agents"
          type="search"
          value={registryQuery()}
        />
        <button
          aria-label="Browse Registry"
          class={ACTION_BUTTON_CLASS}
          disabled={registryLoading()}
          onClick={() => {
            void loadRegistryAgents(registryQuery());
          }}
          type="button"
        >
          {registryLoading() ? "Loading…" : "Browse Registry"}
        </button>
      </div>

      <Show when={registryAgents().length > 0}>
        <ul class="mt-2 flex flex-col gap-1.5">
          <For each={registryAgents()}>
            {(agent) => <RegistryAgentRow agent={agent} />}
          </For>
        </ul>
      </Show>

      <button
        aria-expanded={showCustom() ? "true" : "false"}
        class="text-muted-foreground hover:text-foreground mt-3 cursor-pointer text-[11px] font-medium underline-offset-2 hover:underline"
        onClick={() => {
          setShowCustom((prev) => !prev);
        }}
        type="button"
      >
        {showCustom() ? "Hide custom ACP command" : "Add custom ACP command"}
      </button>
      <Show when={showCustom()}>
        <CustomCommandForm />
      </Show>
    </div>
  );
};

const ProvidersSection = () => {
  onSettled(() => {
    void loadRegistryAgents();
  });

  return (
    <section aria-label="Providers settings" class="max-w-[720px]">
      {sectionTitle("Providers")}
      {sectionHint(
        "Providers are the ACP clients Profiles assign to mission roles. Register a client, install the app-managed binary when the host PATH is missing or blocked, or set a binary path override."
      )}

      <Show when={providerActionError()}>
        {(error) => (
          <p
            class="text-destructive mt-2 text-[11.5px]"
            data-testid="provider-action-error"
            role="alert"
          >
            {error()}
          </p>
        )}
      </Show>

      <div class="mt-3 flex flex-col gap-2">
        <For each={harnessCatalog()}>
          {(entry) => <ProviderCard entry={entry} />}
        </For>
      </div>

      <AddAcpClientPanel />
    </section>
  );
};

export const SettingsPage = () => {
  const navigate = useNavigate();
  const [tab, setTab] = createSignal<SettingsTab>("general");

  const goBack = (): void => {
    navigate("/");
  };

  onSettled(() => {
    void refreshProfiles();
    void refreshHarnessCatalog();
    const onKeyDown = (event: KeyboardEvent): void => {
      if (event.key === "Escape") {
        event.preventDefault();
        goBack();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  });

  return (
    <div class="bg-background text-foreground flex h-screen flex-col">
      <header class="border-border bg-muted flex h-[40px] shrink-0 items-center gap-3 border-b px-3">
        <button
          aria-label="Back to Workspace"
          class="text-muted-foreground hover:bg-accent hover:text-foreground inline-flex cursor-pointer items-center gap-1.5 rounded-md px-2 py-1 text-[11.5px] font-medium transition-colors"
          onClick={goBack}
          type="button"
        >
          <FiArrowLeft size={13} />
          Back to Workspace
        </button>
        <span class="text-foreground text-xs font-semibold tracking-tight">
          Settings
        </span>
        <span class="text-muted-foreground ml-auto font-mono text-[10.5px]">
          Esc
        </span>
      </header>

      <div class="flex min-h-0 flex-1">
        <nav
          aria-label="Settings sections"
          class="border-border bg-muted flex w-[180px] shrink-0 flex-col gap-0.5 border-r p-2"
          role="tablist"
        >
          <For each={TABS}>
            {(entry) => (
              <button
                aria-selected={tab() === entry.id ? "true" : "false"}
                class={`cursor-pointer rounded-md px-2 py-1.5 text-left text-[12px] font-medium transition-colors ${
                  tab() === entry.id
                    ? "bg-accent text-foreground"
                    : "text-muted-foreground hover:bg-accent hover:text-foreground"
                }`}
                onClick={() => setTab(entry.id)}
                role="tab"
                type="button"
              >
                {entry.label}
              </button>
            )}
          </For>
        </nav>

        <main class="min-h-0 flex-1 overflow-y-auto p-6">
          <Show when={tab() === "general"}>
            <GeneralSection />
          </Show>
          <Show when={tab() === "profiles"}>
            <ProfilesSection />
          </Show>
          <Show when={tab() === "providers"}>
            <ProvidersSection />
          </Show>
        </main>
      </div>
    </div>
  );
};
