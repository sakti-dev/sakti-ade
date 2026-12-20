import { cleanup, Scroll, signal, Text, View, type JSX } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import { RuntimeManager } from "./RuntimeManager";
import type { AgentProbe } from "./installation-api";
import { ChoiceField } from "./controls";
import {
  AgentError,
  issue,
  loadAgentCatalog,
  loadAgents,
  ranked,
  recordPick,
  sameConfiguration,
  savePreferences,
  type AgentData,
  type AgentDescriptor,
  type AgentPreferences,
  type AgentSelection,
  type RuntimeEnablement,
} from "./api";
import { ComposerModelPicker } from "./ComposerModelPicker";
import { useModelPicker } from "./useModelPicker";
import { configuredModels, modelPreferences, refreshModelPreferences } from "./model-preferences";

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
    const error = issue(data, s, false, modelPreferences(c.agent_id)?.custom);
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
  const dirty = signal(false);
  const life = new AbortController();
  let pending: Job | undefined;
  const runtimeSaves: { enablement: RuntimeEnablement; done: () => void }[] = [];
  cleanup(() => {
    life.abort();
    for (const { done } of runtimeSaves.splice(0)) done();
  });

  const locked = () => busy() || retry();
  const current = () =>
    props.settings ? (data()?.preferences.default_selection ?? null) : props.value;
  const picked = () => draft();
  const agent = () =>
    data()?.catalog.agents.find((a) => a.agent_id === picked()?.configuration.agent_id);
  const visibleModels = (agent: AgentDescriptor) =>
    configuredModels(agent).filter(
      (model) => !modelPreferences(agent.agent_id)?.hidden.includes(model.model_id),
    );
  const choices = () => (data() ? ranked(data()!) : []);
  const disabledRuntimes = () => data()?.preferences.disabled_agent_ids ?? [];
  const settingsPicker = props.settings
    ? useModelPicker({
        agents: choices,
        selection: draft,
        isDisabled: (id) => locked() || disabledRuntimes().includes(id),
      })
    : undefined;
  const changed = () => {
    if (!props.settings) return dirty();
    const next = picked();
    const saved = current();
    if (!next || !saved) return next !== saved;
    return (
      next.profile_id !== saved.profile_id ||
      !sameConfiguration(next.configuration, saved.configuration)
    );
  };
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
    return d && s
      ? issue(d, s, requireAvailable, modelPreferences(s.configuration.agent_id)?.custom)
      : null;
  }
  function change(s: AgentSelection | null) {
    if (locked()) return;
    draft.set(s);
    dirty.set(true);
    notice.set("");
  }
  function begin() {
    if (!data() || locked()) return;
    draft.set(current());
    dirty.set(false);
    advanced.set(false);
    notice.set("");
    editing.set(true);
  }
  async function load() {
    if (locked()) return;
    busy.set(true);
    try {
      const d = await loadAgents(life.signal);
      if (!life.signal.aborted) {
        for (const agent of d.catalog.agents) void refreshModelPreferences(agent.agent_id);
        data.set(d);
        if (props.settings) draft.set(d.preferences.default_selection);
        notice.set("");
      }
    } catch {
      if (!life.signal.aborted) {
        notice.set("Could not load agent settings. Check the Host and reload.");
      }
    } finally {
      if (!life.signal.aborted) {
        busy.set(false);
        saveNextRuntime();
      }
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
        if (props.settings) draft.set(current());
        if (e.code === "stale_revision") {
          data.set(null);
          editing.set(false);
        }
      } else {
        retry.set(true);
        notice.set("Could not confirm this action. Retry the same request.");
      }
    } finally {
      if (!life.signal.aborted) {
        busy.set(false);
        saveNextRuntime();
      }
    }
  }
  function start(job: Job) {
    if (pending || busy()) return;
    pending = job;
    return attempt();
  }
  function persist(
    selection: AgentSelection | null,
    pins: string[],
    enablement?: RuntimeEnablement,
  ) {
    const d = data();
    if (!d || locked()) return;
    const revision = d.preferences.revision,
      id = crypto.randomUUID();
    return start(async (signal) => {
      const prefs = await savePreferences(id, revision, selection, pins, signal, enablement);
      return () => {
        const preserveDraft = enablement && changed();
        writePrefs(prefs);
        if (props.settings && !preserveDraft) draft.set(prefs.default_selection);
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
  function saveNextRuntime() {
    if (life.signal.aborted || pending || locked() || !data()) return;
    const next = runtimeSaves.shift();
    // Build the request after the previous save supplies its confirmed revision.
    if (next) void persist(current(), pinned(), next.enablement)?.then(next.done);
  }
  function saveRuntime(agent_id: string, enabled: boolean) {
    return new Promise<void>((done) => {
      if (life.signal.aborted) return done();
      runtimeSaves.push({ enablement: { agent_id, enabled }, done });
      saveNextRuntime();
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
  function saveDefault() {
    if (changed() && !problem(false)) persist(picked(), pinned());
  }
  function setDefaultPickerOpen(open: boolean) {
    const wasOpen = settingsPicker?.open();
    settingsPicker?.setOpen(open);
    if (wasOpen && !open) saveDefault();
  }
  function apply() {
    const s = picked(),
      d = data();
    if (!d || locked() || !changed() || problem(true)) return;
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
              <If when={!props.settings}>
                <Text class="text-sm text-foreground">
                  {current()
                    ? "Selected: " + describe(current(), d())
                    : d().preferences.default_selection
                      ? "Using default: " + describe(d().preferences.default_selection, d())
                      : "No agent override"}
                </Text>
              </If>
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
                when={props.settings || editing()}
                else={<ActionButton label="Choose agent" disabled={locked()} onPress={begin} />}
              >
                <If
                  when={settingsPicker}
                  else={
                    <ChoiceField
                      label="Runtime"
                      disabled={locked()}
                      value={picked()?.configuration.agent_id ?? ""}
                      items={[
                        {
                          value: "",
                          title: "Use Host default",
                        },
                        ...choices().map((a) => ({
                          value: a.agent_id,
                          title: agentTitle(a, d().preferences),
                          disabled:
                            a.availability === "unsupported" ||
                            disabledRuntimes().includes(a.agent_id),
                        })),
                      ]}
                      onChange={setAgent}
                    />
                  }
                >
                  {(picker) => (
                    <View class="min-w-0 items-start">
                      <ComposerModelPicker
                        picker={picker()}
                        disabled={locked()}
                        settings
                        onOpenChange={setDefaultPickerOpen}
                      />
                    </View>
                  )}
                </If>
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
                        if (props.settings) saveDefault();
                      }
                    }}
                  />
                </If>
                <If when={picked()}>
                  <If when={!props.settings}>
                    <Text class="text-sm text-foreground">
                      {"Draft: " + describe(picked(), d())}
                    </Text>
                  </If>
                  <If when={props.settings ? undefined : agent()}>
                    {(a) => (
                      <View class="gap-2">
                        <If
                          when={visibleModels(a()).length > 0 || a().options.length > 0}
                          else={
                            <Text class="text-sm text-muted-foreground">
                              Runtime defaults only. No model or options advertised.
                            </Text>
                          }
                        >
                          <ActionButton
                            label={advanced() ? "Hide advanced choices" : "Advanced choices"}
                            disabled={locked()}
                            onPress={() => advanced.set(!advanced())}
                          />
                          <If when={advanced()}>
                            <If
                              when={visibleModels(a()).length > 0}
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
                                  ...visibleModels(a()).map((m) => ({
                                    value: m.model_id,
                                    title: m.name,
                                  })),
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
                </If>
                <If when={!props.settings}>
                  <View class="flex-row flex-wrap gap-2">
                    <ActionButton
                      label="Use selection"
                      disabled={locked() || !changed() || !!problem(true)}
                      onPress={apply}
                    />
                    <ActionButton
                      label="Cancel"
                      disabled={locked()}
                      onPress={() => editing.set(false)}
                    />
                  </View>
                </If>
              </If>
            </View>
            <If when={props.settings}>
              <View class="flex-row items-center justify-between gap-2">
                <Text class="text-base font-semibold text-foreground">Runtimes</Text>
                <ActionButton
                  label="Refresh catalog"
                  variant="secondary"
                  disabled={locked() || changed()}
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
                onEnablement={props.settings ? saveRuntime : undefined}
                enablementDisabled={changed()}
                initialAgent={(editing() ? picked() : current())?.configuration.agent_id ?? null}
              />
            </If>
            <If when={props.settings && !changed() && choices().length > 0}>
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
