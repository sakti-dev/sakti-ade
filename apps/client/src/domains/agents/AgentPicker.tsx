import { cleanup, Scroll, signal, Text, View, type JSX } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import { RuntimeManager } from "./RuntimeManager";
import type { AgentProbe } from "./installation-api";
import { ChoiceField, ProfileNameField } from "./controls";
import {
  AgentError,
  createProfile,
  issue,
  loadAgentCatalog,
  loadAgents,
  profileName,
  ranked,
  recordPick,
  savePreferences,
  type AgentData,
  type AgentDescriptor,
  type AgentPreferences,
  type AgentSelection,
  type RuntimeEnablement,
} from "./api";

export interface AgentPickerProps {
  value: AgentSelection | null;
  onChange(value: AgentSelection | null): void;
}
export function AgentPicker(props: AgentPickerProps): JSX.Element {
  return <AgentEditor settings={false} value={props.value} onChange={(v) => props.onChange(v)} />;
}
export function AgentsSettings(): JSX.Element {
  return (
    <Scroll class="flex-1">
      <View class="mx-auto w-full max-w-[1036px] gap-4 px-5 py-6">
        <Text class="text-xl font-semibold text-foreground">Providers</Text>
        <AgentEditor settings={true} value={null} onChange={() => {}} />
      </View>
    </Scroll>
  );
}

function describe(s: AgentSelection | null, data: AgentData | null) {
  if (!s) return "Not set";
  const c = s.configuration,
    a = data?.catalog.agents.find((a) => a.agent_id === c.agent_id);
  const p = data?.profiles.profiles.find((p) => p.profile_id === s.profile_id);
  const parts = [a?.name ?? c.agent_id, c.model ?? "Runtime default model"];
  for (const [k, v] of Object.entries(c.options)) parts.push(k + ": " + v);
  if (s.profile_id) parts.push(p ? "Profile: " + p.name : "Profile not found");
  if (!a) parts.push("Not in catalog");
  else if (a.availability !== "available") parts.push(a.availability);
  if (data) {
    const error = issue(data, s, false);
    if (error === "unsupported_configuration" && a?.availability !== "unsupported")
      parts.push("Configuration no longer supported");
    if (error === "profile_mismatch" && p) parts.push("Profile no longer matches");
  }
  return parts.join(" · ");
}
function agentTitle(a: AgentDescriptor, prefs: AgentPreferences) {
  const pinned = prefs.agents.some((p) => p.agent_id === a.agent_id && p.pinned);
  return a.name + " · " + a.availability + (pinned ? " · pinned" : "");
}

type Job = (signal: AbortSignal) => Promise<() => void>;
// Selection edits are drafts. Only committing an explicit picker action records a pick.
// Preferences, profile creation, reloads and moving focus never write selection events.
function AgentEditor(props: AgentPickerProps & { settings: boolean }): JSX.Element {
  const data = signal<AgentData | null>(null),
    busy = signal(false),
    retry = signal(false),
    notice = signal("");
  const editing = signal(false),
    draft = signal<AgentSelection | null>(null),
    advanced = signal(false);
  const savingProfile = signal(false),
    name = signal(""),
    dirty = signal(false);
  const life = new AbortController();
  let pending: Job | undefined;
  cleanup(() => life.abort());

  const locked = () => busy() || retry();
  const current = () =>
    props.settings ? (data()?.preferences.default_selection ?? null) : props.value;
  const picked = () => draft();
  const agent = () =>
    data()?.catalog.agents.find((a) => a.agent_id === picked()?.configuration.agent_id);
  const choices = () => (data() ? ranked(data()!) : []);
  const disabledRuntimes = () => data()?.preferences.disabled_agent_ids ?? [];
  const available = () =>
    choices().filter(
      (a) => a.availability === "available" && !disabledRuntimes().includes(a.agent_id),
    );
  const pinned = () =>
    data()
      ?.preferences.agents.filter((p) => p.pinned)
      .map((p) => p.agent_id) ?? [];
  function writePrefs(p: AgentPreferences) {
    const d = data();
    if (d) data.set({ ...d, preferences: p });
  }
  // A probe updates capability evidence only, never a draft, profile, favorite or default.
  function applyProbe(p: AgentProbe) {
    const d = data();
    if (!d) return;
    const agents = d.catalog.agents.map((a): AgentDescriptor => {
      if (a.agent_id !== p.agent_id) return a;
      const advertised =
        p.catalog ?? (p.status === "ready" ? { ...a, models: [], options: [] } : a);
      return {
        ...advertised,
        name: a.name,
        availability:
          p.status === "ready"
            ? "available"
            : p.status === "policy_unsupported" || p.status === "incompatible"
              ? "unsupported"
              : "unavailable",
      };
    });
    data.set({ ...d, catalog: { agents } });
  }
  function problem(requireAvailable: boolean) {
    const d = data(),
      s = picked();
    if (s && disabledRuntimes().includes(s.configuration.agent_id)) return "agent_unavailable";
    return d && s ? issue(d, s, requireAvailable) : null;
  }
  function change(s: AgentSelection | null) {
    if (locked()) return;
    draft.set(s);
    dirty.set(true);
    notice.set("");
    savingProfile.set(false);
    name.set("");
  }
  function begin() {
    if (!data() || locked()) return;
    draft.set(current());
    dirty.set(false);
    advanced.set(false);
    savingProfile.set(false);
    name.set("");
    notice.set("");
    editing.set(true);
  }
  async function load() {
    if (locked()) return;
    busy.set(true);
    try {
      const d = await loadAgents(life.signal);
      if (!life.signal.aborted) {
        data.set(d);
        notice.set("");
      }
    } catch {
      if (!life.signal.aborted) {
        notice.set("Could not load agent settings. Check the Host and reload.");
      }
    } finally {
      if (!life.signal.aborted) busy.set(false);
    }
  }
  async function attempt() {
    const job = pending;
    if (!job || busy() || life.signal.aborted) return;
    busy.set(true);
    retry.set(false);
    notice.set("");
    try {
      const apply = await job(life.signal);
      if (!life.signal.aborted) {
        pending = undefined;
        apply();
      }
    } catch (e) {
      if (life.signal.aborted) return;
      if (e instanceof AgentError && e.code !== "store_unavailable") {
        pending = undefined;
        notice.set(e.message);
        if (e.code === "stale_revision") {
          data.set(null);
          editing.set(false);
        }
      } else {
        retry.set(true);
        notice.set("Could not confirm this action. Retry the same request.");
      }
    } finally {
      if (!life.signal.aborted) busy.set(false);
    }
  }
  function start(job: Job) {
    if (pending || busy()) return;
    pending = job;
    void attempt();
  }
  function persist(
    selection: AgentSelection | null,
    pins: string[],
    close: boolean,
    enablement?: RuntimeEnablement,
  ) {
    const d = data();
    if (!d || locked()) return;
    const revision = d.preferences.revision,
      id = crypto.randomUUID();
    start(async (signal) => {
      const prefs = await savePreferences(id, revision, selection, pins, signal, enablement);
      return () => {
        writePrefs(prefs);
        if (close) editing.set(false);
        notice.set(
          enablement
            ? enablement.enabled
              ? "Runtime enabled."
              : "Runtime disabled."
            : "Preferences saved.",
        );
        if (enablement) void refreshRuntimeCatalog(prefs.revision);
      };
    });
  }
  async function refreshRuntimeCatalog(revision: number) {
    try {
      const catalog = await loadAgentCatalog(life.signal);
      const current = data();
      if (!life.signal.aborted && current?.preferences.revision === revision)
        data.set({ ...current, catalog });
    } catch {
      // The confirmed enablement remains authoritative until the catalog can refresh.
    }
  }
  function apply() {
    const s = picked(),
      d = data();
    if (!d || locked() || !dirty() || problem(!props.settings)) return;
    if (props.settings) {
      persist(s, pinned(), true);
      return;
    }
    if (s === null) {
      editing.set(false);
      props.onChange(null);
      return;
    }
    const id = crypto.randomUUID();
    start(async (signal) => {
      const prefs = await recordPick(id, s, signal);
      return () => {
        writePrefs(prefs);
        editing.set(false);
        props.onChange(s);
      };
    });
  }
  function saveProfile() {
    const s = picked(),
      n = name(),
      d = data();
    if (!d || !s || locked() || problem(false) || !profileName(n)) return;
    const id = crypto.randomUUID();
    start(async (signal) => {
      const p = await createProfile(id, n, s.configuration, signal);
      return () => {
        const next = [...d.profiles.profiles.filter((item) => item.profile_id !== p.profile_id), p];
        data.set({ ...d, profiles: { profiles: next } });
        savingProfile.set(false);
        name.set("");
        notice.set("Profile saved: " + p.name);
      };
    });
  }
  function setAgent(id: string) {
    advanced.set(false);
    change(
      id === ""
        ? null
        : { configuration: { agent_id: id, model: null, options: {} }, profile_id: null },
    );
  }
  function setModel(value: string) {
    const s = picked();
    if (s)
      change({
        configuration: { ...s.configuration, model: value === "" ? null : value },
        profile_id: null,
      });
  }
  function setOption(key: string, index: string) {
    const s = picked(),
      option = agent()?.options.find((o) => o.option_id === key);
    if (!s || !option) return;
    const options = { ...s.configuration.options };
    if (index === "") delete options[key];
    else {
      const value = option.values[Number(index)];
      if (value === undefined) return;
      Object.defineProperty(options, key, {
        enumerable: true,
        writable: true,
        configurable: true,
        value,
      });
    }
    change({ configuration: { ...s.configuration, options }, profile_id: null });
  }
  void load();
  return (
    <View class={props.settings ? "gap-4" : "gap-2"}>
      <If when={!props.settings}>
        <Text class="text-sm font-semibold text-foreground">Agent</Text>
      </If>
      <If when={data()}>
        {(d) => (
          <View class={props.settings ? "gap-5" : "gap-2"}>
            <View class={props.settings ? "gap-2 rounded-[9px] bg-card p-4" : "gap-2"}>
              <If when={props.settings}>
                <Text class="text-base font-semibold text-foreground">Default agent</Text>
              </If>
              <Text class="text-sm text-foreground">
                {props.settings
                  ? "Explicit default: " + describe(current(), d())
                  : current()
                    ? "Selected: " + describe(current(), d())
                    : d().preferences.default_selection
                      ? "Using default: " + describe(d().preferences.default_selection, d())
                      : "No agent override"}
              </Text>
              <If
                when={
                  props.settings &&
                  disabledRuntimes().includes(current()?.configuration.agent_id ?? "")
                }
              >
                <Text class="text-sm text-destructive">
                  Your default runtime is disabled. Choose a replacement or enable it again.
                </Text>
              </If>
              <If
                when={
                  !props.settings &&
                  !current() &&
                  !d().preferences.default_selection &&
                  !editing() &&
                  available().length === 1
                }
              >
                <Text class="text-sm text-muted-foreground">
                  {"Suggested: " + available()[0].name + " with runtime defaults"}
                </Text>
              </If>
              <If when={choices().length > 0 && available().length === 0}>
                <Text class="text-sm text-muted-foreground">
                  No supported runtime is available on this Host.
                </Text>
              </If>
              <If when={choices().length === 0}>
                <Text class="text-sm text-muted-foreground">This Host advertises no agents.</Text>
              </If>
              <If
                when={editing()}
                else={
                  <ActionButton
                    label={props.settings ? "Edit default" : "Choose agent"}
                    variant={props.settings ? "secondary" : undefined}
                    disabled={locked()}
                    onPress={begin}
                  />
                }
              >
                <ChoiceField
                  label="Runtime"
                  disabled={locked()}
                  value={picked()?.configuration.agent_id ?? ""}
                  items={[
                    {
                      value: "",
                      title: props.settings ? "No explicit default" : "Use Host default",
                    },
                    ...choices().map((a) => ({
                      value: a.agent_id,
                      title: agentTitle(a, d().preferences),
                      disabled:
                        a.availability === "unsupported" || disabledRuntimes().includes(a.agent_id),
                    })),
                  ]}
                  onChange={setAgent}
                />
                <If when={d().profiles.profiles.length > 0}>
                  <ChoiceField
                    label="Saved profile"
                    disabled={locked()}
                    value={picked()?.profile_id ?? null}
                    items={d().profiles.profiles.map((p) => ({
                      value: p.profile_id,
                      title: p.name + " · " + p.selection.agent_id,
                    }))}
                    onChange={(id) => {
                      const p = d().profiles.profiles.find((p) => p.profile_id === id);
                      if (p) {
                        change({ configuration: p.selection, profile_id: id });
                        advanced.set(false);
                      }
                    }}
                  />
                </If>
                <If when={picked()}>
                  <Text class="text-sm text-foreground">{"Draft: " + describe(picked(), d())}</Text>
                  <If when={agent()}>
                    {(a) => (
                      <View class="gap-2">
                        <If
                          when={a().models.length > 0 || a().options.length > 0}
                          else={
                            <Text class="text-sm text-muted-foreground">
                              Runtime defaults only. No model or options advertised.
                            </Text>
                          }
                        >
                          <If when={!props.settings}>
                            <ActionButton
                              label={advanced() ? "Hide advanced choices" : "Advanced choices"}
                              disabled={locked()}
                              onPress={() => advanced.set(!advanced())}
                            />
                          </If>
                          <If when={props.settings || advanced()}>
                            <If
                              when={a().models.length > 0}
                              else={
                                <Text class="text-sm text-muted-foreground">
                                  Runtime default model only.
                                </Text>
                              }
                            >
                              <ChoiceField
                                label="Model"
                                value={picked()?.configuration.model ?? ""}
                                disabled={locked()}
                                items={[
                                  { value: "", title: "Runtime default model" },
                                  ...a().models.map((m) => ({ value: m.model_id, title: m.name })),
                                ]}
                                onChange={setModel}
                              />
                            </If>
                            <Each of={a().options} key={(o) => o.option_id}>
                              {(o) => (
                                <ChoiceField
                                  label={o().name}
                                  disabled={locked()}
                                  value={optionIndex(
                                    o().values,
                                    picked()?.configuration.options,
                                    o().option_id,
                                  )}
                                  items={[
                                    { value: "", title: "Runtime default" },
                                    ...o().values.map((v, i) => ({
                                      value: String(i),
                                      title: v || "(empty value)",
                                    })),
                                  ]}
                                  onChange={(index) => setOption(o().option_id, index)}
                                />
                              )}
                            </Each>
                          </If>
                        </If>
                      </View>
                    )}
                  </If>
                  <If when={problem(!props.settings)}>
                    {(code) => (
                      <Text class="text-sm text-destructive">{new AgentError(code()).message}</Text>
                    )}
                  </If>
                  <If when={!problem(false)}>
                    <If
                      when={savingProfile()}
                      else={
                        <ActionButton
                          label="Save as profile"
                          disabled={locked()}
                          onPress={() => savingProfile.set(true)}
                        />
                      }
                    >
                      <ProfileNameField
                        value={name()}
                        onChange={(v) => name.set(v)}
                        onSubmit={saveProfile}
                        disabled={locked()}
                      />
                      <If when={!!name() && !profileName(name())}>
                        <Text class="text-sm text-destructive">
                          Use a nonblank name of up to 128 bytes without control characters.
                        </Text>
                      </If>
                      <ActionButton
                        label="Save profile"
                        disabled={locked() || !profileName(name())}
                        onPress={saveProfile}
                      />
                    </If>
                  </If>
                </If>
                <View class="flex-row flex-wrap gap-2">
                  <ActionButton
                    label={props.settings ? "Save default" : "Use selection"}
                    disabled={locked() || !dirty() || !!problem(!props.settings)}
                    onPress={apply}
                  />
                  <ActionButton
                    label="Cancel"
                    disabled={locked()}
                    onPress={() => editing.set(false)}
                  />
                </View>
              </If>
            </View>
            <If when={props.settings}>
              <View class="flex-row items-center justify-between gap-2">
                <Text class="text-base font-semibold text-foreground">Runtimes</Text>
                <ActionButton
                  label="Refresh catalog"
                  variant="secondary"
                  disabled={locked() || editing()}
                  onPress={() => void load()}
                />
              </View>
            </If>
            <If when={choices().length > 0}>
              <RuntimeManager
                embedded={props.settings}
                agents={choices()}
                disabled={locked()}
                onProbe={applyProbe}
                disabledAgentIds={disabledRuntimes()}
                onEnablement={
                  props.settings && !editing()
                    ? (agent_id, enabled) =>
                        persist(current(), pinned(), false, { agent_id, enabled })
                    : undefined
                }
                initialAgent={(editing() ? picked() : current())?.configuration.agent_id ?? null}
              />
            </If>
            <If when={props.settings && !editing() && choices().length > 0}>
              <ChoiceField
                label="Change pin"
                value={null}
                disabled={locked()}
                items={choices().map((a) => ({
                  value: a.agent_id,
                  title: (pinned().includes(a.agent_id) ? "Unpin " : "Pin ") + a.name,
                }))}
                onChange={(id) =>
                  persist(
                    d().preferences.default_selection,
                    pinned().includes(id) ? pinned().filter((p) => p !== id) : [...pinned(), id],
                    false,
                  )
                }
              />
            </If>
          </View>
        )}
      </If>
      <If when={busy()}>
        <Text class="text-sm text-muted-foreground">Contacting Host…</Text>
      </If>
      <If when={!!notice()}>
        <Text class="text-sm text-foreground">{notice()}</Text>
      </If>
      <If when={retry()}>
        <ActionButton label="Retry same action" disabled={busy()} onPress={() => void attempt()} />
      </If>
      <If when={!data() && !busy()}>
        <ActionButton label="Reload agents" onPress={() => void load()} />
      </If>
    </View>
  );
}
function optionIndex(values: string[], options: Record<string, string> | undefined, key: string) {
  return options && Object.prototype.hasOwnProperty.call(options, key)
    ? String(values.indexOf(options[key]))
    : "";
}
