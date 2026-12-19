import { cleanup, signal, Text, View, windowSize, type JSX } from "nsh";
import { Button, Switch } from "nsh/base";
import { ActionButton } from "~/shared/ui/plan-controls";
import { ChoiceField } from "./controls";
import type { AgentDescriptor } from "./api";
import {
  InstallationError,
  installAgent,
  installFailure,
  probeAgent,
  readInstallation,
  type AgentInstallation,
  type AgentProbe,
  type InstallAgentRequest,
} from "./installation-api";

// Preserve an unconfirmed ID across navigation in this Client, not in a saved profile or selection.
// After process restart, GET recovers any accepted operation. Mounting never submits one.
const receipts = new Map<string, InstallAgentRequest>();
function stateText(i: AgentInstallation) {
  switch (i.state) {
    case "not_installed":
      return "No managed installation.";
    case "installing":
      return "Installing version " + i.requested_version + "…";
    case "installed":
      return "Managed installation available.";
    case "unsupported_platform":
      return "No managed distribution is available for this platform.";
    case "failed":
      return "Installation failed. " + (i.error_code ? installFailure[i.error_code] : "");
  }
}
function probeText(p: AgentProbe) {
  switch (p.status) {
    case "ready":
      return "Ready for read-only requests. No model prompt was sent.";
    case "auth_required":
      return "Sign-in required. Sign in separately, then check again.";
    case "incompatible":
      return p.agent_id === "pi"
        ? "Pi did not respond in RPC mode. Check the installed Pi CLI version."
        : "This runtime is incompatible. Check its version and required bridge.";
    case "unavailable":
      return p.agent_id === "pi"
        ? "Install Pi CLI on the Host or set SAKTI_PI_BIN, then check again."
        : "Runtime unavailable. Check the installation and its prerequisites.";
    case "policy_unsupported":
      return "This runtime cannot enforce no-tools mode. Choose a different runtime.";
  }
}
export function RuntimeManager(props: {
  agents: AgentDescriptor[];
  initialAgent: string | null;
  embedded?: boolean;
  disabledAgentIds?: string[];
  onEnablement?: (agentId: string, enabled: boolean) => void | Promise<void>;
  disabled: boolean;
  onProbe: (result: AgentProbe) => void;
}): JSX.Element {
  const expanded = signal(!!props.embedded),
    target = signal<string | null>(null);
  const state = signal<AgentInstallation | null>(null),
    probe = signal<AgentProbe | null>(null);
  const modelsOpen = signal(false);
  const notice = signal(""),
    working = signal<"read" | "poll" | "install" | "probe" | null>(null);
  const enabling = signal(false);
  const ambiguous = signal(false),
    stale = signal(false);
  let life = new AbortController(),
    timer: ReturnType<typeof setTimeout> | undefined;
  let enableAfterInstall = false;
  function stopTimer() {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
  }
  function stop() {
    stopTimer();
    life.abort();
  }
  cleanup(stop);
  const foreground = () => (working() === "poll" ? null : working());
  const locked = () => props.disabled || foreground() !== null;
  const descriptor = () => props.agents.find((a) => a.agent_id === target());
  const name = () => descriptor()?.name ?? "";
  const isEnabled = (id: string) => !props.disabledAgentIds?.includes(id);
  const ready = () => descriptor()?.availability === "available";
  const sideBySide = () => windowSize().width >= 960;
  function select(id: string | null) {
    stop();
    life = new AbortController();
    enableAfterInstall = false;
    enabling.set(false);
    target.set(id);
    modelsOpen.set(false);
    state.set(null);
    probe.set(null);
    notice.set("");
    working.set(null);
    stale.set(false);
    ambiguous.set(!!id && id !== "pi" && receipts.has(id));
    if (id && id !== "pi") void refresh();
  }
  function show() {
    if (locked()) return;
    if (expanded()) {
      select(null);
      expanded.set(false);
      return;
    }
    expanded.set(true);
    const initial = props.initialAgent;
    select(
      initial && props.agents.some((a) => a.agent_id === initial)
        ? initial
        : props.agents.length === 1
          ? props.agents[0].agent_id
          : null,
    );
  }
  function display(i: AgentInstallation) {
    const previous = state();
    if (
      !previous ||
      previous.state !== i.state ||
      previous.request_id !== i.request_id ||
      previous.requested_version !== i.requested_version ||
      previous.active_version !== i.active_version ||
      previous.error_code !== i.error_code
    )
      state.set(i);
    stale.set(false);
    notice.set("");
    const receipt = receipts.get(i.agent_id);
    if (
      receipt &&
      i.request_id === receipt.request_id &&
      i.requested_version === receipt.expected_version
    ) {
      receipts.delete(i.agent_id);
    }
    ambiguous.set(receipts.has(i.agent_id));
    stopTimer();
    if (i.state === "installing")
      timer = setTimeout(() => {
        timer = undefined;
        void refresh(true);
      }, 800);
    else if (enableAfterInstall && !ambiguous()) {
      enableAfterInstall = false;
      if (i.state === "installed") {
        const scope = life.signal;
        queueMicrotask(() => {
          if (!scope.aborted) void check(true);
        });
      } else enabling.set(false);
    }
  }
  async function refresh(background = false) {
    const id = target(),
      scope = life.signal;
    if (!id || working() || scope.aborted) return;
    stopTimer();
    working.set(background ? "poll" : "read");
    try {
      const next = await readInstallation(id, scope);
      if (!scope.aborted) display(next);
    } catch (err) {
      if (!scope.aborted) {
        enabling.set(false);
        enableAfterInstall = false;
        stale.set(true);
        notice.set(
          err instanceof InstallationError
            ? err.message
            : "Could not read installation status. Refresh to check again.",
        );
      }
    } finally {
      if (!scope.aborted) working.set(null);
    }
  }
  function mayInstall() {
    const i = state();
    return (
      !!i &&
      !stale() &&
      i.state !== "installing" &&
      (ambiguous() ||
        (i.state !== "unsupported_platform" &&
          (i.active_version !== i.requested_version || i.state === "failed")))
    );
  }
  async function install(turnOn = false) {
    const id = target(),
      i = state(),
      scope = life.signal;
    if (!id || !i || locked() || scope.aborted || !mayInstall()) return;
    enableAfterInstall = turnOn;
    const request = receipts.get(id) ?? {
      request_id: crypto.randomUUID(),
      expected_version: i.requested_version,
    };
    receipts.set(id, request);
    working.set("install");
    stopTimer();
    notice.set("");
    probe.set(null);
    try {
      const next = await installAgent(id, request, scope);
      if (!scope.aborted) display(next);
    } catch (err) {
      if (scope.aborted) return;
      enabling.set(false);
      enableAfterInstall = false;
      if (err instanceof InstallationError && err.code !== "store_unavailable") {
        receipts.delete(id);
        ambiguous.set(false);
        stale.set(true);
        notice.set(err.message);
      } else {
        ambiguous.set(true);
        notice.set(
          props.embedded
            ? "Installation was not confirmed. Refresh status or use the switch to retry."
            : "Installation was not confirmed. Refresh status or retry the same request.",
        );
      }
    } finally {
      if (!scope.aborted) working.set(null);
    }
  }
  async function check(turnOn = false) {
    const id = target(),
      scope = life.signal;
    if (!id || locked() || ambiguous() || state()?.state === "installing" || scope.aborted) return;
    stopTimer();
    working.set("probe");
    notice.set("");
    probe.set(null);
    let installMissing = false;
    try {
      const result = await probeAgent(id, scope);
      if (!scope.aborted) {
        installMissing =
          turnOn &&
          (result.status === "unavailable" ||
            (id === "mistral-vibe" && result.status === "incompatible")) &&
          state()?.active_version == null &&
          mayInstall();
        if (!installMissing) {
          probe.set(result);
          props.onProbe(result);
          if (turnOn && result.status === "ready" && !isEnabled(id))
            await props.onEnablement?.(id, true);
        }
      }
    } catch (err) {
      if (!scope.aborted)
        notice.set(
          err instanceof InstallationError
            ? err.message
            : "Could not check this runtime. Try again.",
        );
    } finally {
      if (!scope.aborted) {
        working.set(null);
        if (turnOn && !installMissing) enabling.set(false);
      }
    }
    if (installMissing && !scope.aborted) await install(true);
  }
  function turnOn() {
    if (enabling() || (ambiguous() && !mayInstall())) return;
    enabling.set(true);
    if (ambiguous()) {
      void install(true);
    } else {
      void check(true);
    }
  }
  if (props.embedded) {
    const agents = props.agents;
    const initial =
      agents.find((agent) => agent.agent_id === props.initialAgent) ??
      agents.find((agent) => agent.availability === "available") ??
      agents[0];
    select(initial?.agent_id ?? null);
  }
  return (
    <View class="gap-2">
      <If when={!props.embedded}>
        <ActionButton
          label={expanded() ? "Close runtime setup" : "Runtime setup"}
          disabled={locked()}
          onPress={show}
        />
      </If>
      <If when={expanded()}>
        <View
          class={
            props.embedded
              ? "overflow-hidden rounded-[9px] border border-workspace-outline bg-card " +
                (sideBySide() ? "flex-row" : "")
              : "gap-2 rounded-(--radius) border border-border p-3"
          }
        >
          <If
            when={props.embedded}
            else={
              <ChoiceField
                label="Runtime to manage"
                value={target()}
                disabled={locked()}
                items={props.agents.map((a) => ({ value: a.agent_id, title: a.name }))}
                onChange={(id) => {
                  if (!locked() && id !== target() && props.agents.some((a) => a.agent_id === id))
                    select(id);
                }}
              />
            }
          >
            <View
              class={
                "shrink-0 bg-muted " +
                (sideBySide() ? "w-[220px] border-r border-border" : "border-b border-border")
              }
            >
              <Each of={props.agents} key={(agent) => agent.agent_id}>
                {(agent) => (
                  <Button
                    accessibilityLabel={"Manage " + agent().name}
                    selected={target() === agent().agent_id}
                    disabled={props.disabled || working() === "install"}
                    class={
                      "min-h-[56px] gap-0.5 border-b border-border px-3 py-2 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring motion-safe:transition-colors motion-safe:duration-[120ms] " +
                      (target() === agent().agent_id ? "bg-accent" : "hover:bg-accent")
                    }
                    onPress={() => {
                      if (target() !== agent().agent_id) select(agent().agent_id);
                    }}
                  >
                    <Text class="text-sm font-medium text-foreground">{agent().name}</Text>
                    <Text class="text-xs text-muted-foreground">
                      {target() === agent().agent_id && enabling()
                        ? "Enabling…"
                        : !isEnabled(agent().agent_id)
                          ? "Disabled"
                          : agent().availability === "available"
                            ? "Available"
                            : agent().availability === "unavailable"
                              ? "Needs setup"
                              : "Unsupported"}
                    </Text>
                  </Button>
                )}
              </Each>
            </View>
          </If>
          <View class={props.embedded ? "min-w-0 flex-1 gap-3 p-4" : "gap-2"}>
            <If when={props.embedded && !!target()}>
              <Text class="text-sm font-semibold text-foreground">{name()}</Text>
              <Switch
                accessibilityLabel={"Enable " + name()}
                checked={enabling() || (isEnabled(target()!) && ready())}
                disabled={
                  !props.onEnablement || locked() || enabling() || state()?.state === "installing"
                }
                class="min-h-8 flex-row items-center gap-2 rounded-md focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
                trackClass="h-[18px] w-8 justify-center rounded-full bg-input px-[3px] checked:bg-primary"
                thumbClass="size-3 rounded-full bg-foreground checked:translate-x-[14px] checked:bg-primary-foreground motion-safe:transition-transform motion-safe:duration-[120ms]"
                onChange={({ checked }) => {
                  const id = target();
                  if (!id || locked()) return;
                  if (checked) turnOn();
                  else props.onEnablement?.(id, false);
                }}
              >
                <Text class="text-xs text-foreground">{"Enable " + name()}</Text>
              </Switch>
              <If when={!!descriptor()?.models.length}>
                <Button
                  expanded={modelsOpen()}
                  class="self-start rounded-md px-2 py-1 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
                  onPress={() => modelsOpen.set(!modelsOpen())}
                >
                  <Text class="text-xs text-muted-foreground">
                    {modelsOpen()
                      ? "Hide models"
                      : "Show models (" + descriptor()?.models.length + ")"}
                  </Text>
                </Button>
                <If when={modelsOpen()}>
                  <View class="gap-1 rounded-md border border-border p-2">
                    <Each of={descriptor()?.models ?? []} key={(model) => model.model_id}>
                      {(model) => <Text class="text-xs text-foreground">{model().name}</Text>}
                    </Each>
                  </View>
                </If>
              </If>
            </If>
            <If
              when={target()}
              else={
                <Text class="text-sm text-muted-foreground">
                  Choose a runtime to check its installation. This does not change your agent
                  selection.
                </Text>
              }
            >
              <If when={target() === "pi"}>
                <Text class="text-sm text-muted-foreground">
                  Uses Pi CLI installed on the Host.
                </Text>
              </If>
              <If when={state()}>
                {(i) => (
                  <View class="gap-1">
                    <Text class="text-sm text-foreground">
                      {"Registry version: " + i().requested_version}
                    </Text>
                    <Text class="text-sm text-foreground">{stateText(i())}</Text>
                    <Text class="text-sm text-muted-foreground">
                      {"Active managed version: " + (i().active_version ?? "none")}
                    </Text>
                  </View>
                )}
              </If>
              <If when={enabling() || foreground() !== null}>
                <Text class="text-sm text-muted-foreground" accessibilityLiveRegion="polite">
                  {enabling()
                    ? "Enabling runtime…"
                    : foreground() === "probe"
                      ? "Checking compatibility and sign-in…"
                      : foreground() === "install"
                        ? "Requesting installation…"
                        : "Reading installation status…"}
                </Text>
              </If>
              <If when={!!notice()}>
                <Text class="text-sm text-destructive">{notice()}</Text>
              </If>
              <If when={enabling() ? null : probe()}>
                {(p) => (
                  <View class="gap-1">
                    <Text class="text-sm text-foreground">{probeText(p())}</Text>
                    <If when={target() !== "pi" && p().protocol_version !== null}>
                      <Text class="text-sm text-muted-foreground">
                        {"ACP version: " + p().protocol_version}
                      </Text>
                    </If>
                    <If when={p().status === "auth_required" && !!p().sign_in_hint}>
                      <Text class="text-sm text-foreground">{p().sign_in_hint}</Text>
                    </If>
                  </View>
                )}
              </If>
              <View class="flex-row flex-wrap gap-2">
                <If when={target() !== "pi"}>
                  <ActionButton
                    label="Refresh installation status"
                    variant={props.embedded ? "secondary" : undefined}
                    disabled={locked() || enabling()}
                    onPress={() => void refresh()}
                  />
                </If>
                <ActionButton
                  label={"Check " + name()}
                  variant={props.embedded ? "secondary" : undefined}
                  disabled={
                    locked() || enabling() || ambiguous() || state()?.state === "installing"
                  }
                  onPress={() => void check()}
                />
                <If when={!props.embedded && mayInstall()}>
                  <ActionButton
                    label={
                      ambiguous()
                        ? "Retry same installation"
                        : "Install " + name() + " " + state()?.requested_version
                    }
                    disabled={locked()}
                    onPress={() => void install()}
                  />
                </If>
              </View>
            </If>
          </View>
        </View>
      </If>
    </View>
  );
}
