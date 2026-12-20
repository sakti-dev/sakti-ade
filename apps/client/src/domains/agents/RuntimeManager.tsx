import { signal, Text, View, windowSize, type JSX } from "nsh";
import { Button, Switch } from "nsh/base";
import { ActionButton } from "~/shared/ui/plan-controls";
import { ChoiceField } from "./controls";
import { ProviderModels } from "./ProviderModels";
import type { AgentDescriptor } from "./api";
import { installFailure, type AgentInstallation, type AgentProbe } from "./installation-api";
import { useRuntimeSetups } from "./useRuntimeSetups";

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
  const isEnabled = (id: string) => !props.disabledAgentIds?.includes(id);
  const setups = useRuntimeSetups({
    disabled: () => props.disabled,
    embedded: () => !!props.embedded,
    isEnabled,
    onProbe: (result) => props.onProbe(result),
    onEnablement: (id) => props.onEnablement?.(id, true),
  });
  const active = () => setups.get(target() ?? "");
  const state = () => active()?.state() ?? null;
  const probe = () => active()?.probe() ?? null;
  const notice = () => active()?.notice() ?? "";
  const foreground = () => active()?.foreground() ?? null;
  const locked = () => props.disabled || foreground() !== null;
  const enabling = () => active()?.enabling() ?? false;
  const ambiguous = () => active()?.ambiguous() ?? false;
  const mayInstall = () => active()?.mayInstall() ?? false;
  const descriptor = () => props.agents.find((a) => a.agent_id === target());
  const name = () => descriptor()?.name ?? "";
  const ready = () => descriptor()?.availability === "available";
  const sideBySide = () => windowSize().width >= 960;
  function select(id: string | null) {
    if (id) setups.open(id);
    target.set(id);
  }

  function statusText(agent: AgentDescriptor) {
    const setup = setups.get(agent.agent_id);
    if (setup?.enabling()) return "Enabling…";
    if (setup?.state()?.state === "installing") return "Installing…";
    if (!isEnabled(agent.agent_id)) return "Disabled";
    if (agent.availability === "available") return "Available";
    return agent.availability === "unavailable" ? "Needs setup" : "Unsupported";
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
                    class={
                      "min-h-[56px] gap-0.5 border-b border-border px-3 py-2 focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring motion-safe:transition-colors motion-safe:duration-[120ms] " +
                      (target() === agent().agent_id ? "bg-accent" : "hover:bg-accent")
                    }
                    onPress={() => {
                      if (target() !== agent().agent_id) select(agent().agent_id);
                    }}
                  >
                    <Text class="text-sm font-medium text-foreground">{agent().name}</Text>
                    <Text class="text-xs text-muted-foreground">{statusText(agent())}</Text>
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
                  !props.onEnablement ||
                  locked() ||
                  setups.enabling() ||
                  state()?.state === "installing"
                }
                class="min-h-8 flex-row items-center gap-2 rounded-md focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
                trackClass="h-[18px] w-8 justify-center rounded-full bg-input px-[3px] checked:bg-primary"
                thumbClass="size-3 rounded-full bg-foreground checked:translate-x-[14px] checked:bg-primary-foreground motion-safe:transition-transform motion-safe:duration-[120ms]"
                onChange={({ checked }) => {
                  const id = target();
                  if (!id || locked() || setups.enabling()) return;
                  if (checked) active()?.turnOn();
                  else props.onEnablement?.(id, false);
                }}
              >
                <Text class="text-xs text-foreground">{"Enable " + name()}</Text>
              </Switch>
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
                    onPress={() => void active()?.refresh()}
                  />
                </If>
                <ActionButton
                  label={"Check " + name()}
                  variant={props.embedded ? "secondary" : undefined}
                  disabled={
                    locked() || enabling() || ambiguous() || state()?.state === "installing"
                  }
                  onPress={() => void active()?.check()}
                />
                <If when={!props.embedded && mayInstall()}>
                  <ActionButton
                    label={
                      ambiguous()
                        ? "Retry same installation"
                        : "Install " + name() + " " + state()?.requested_version
                    }
                    disabled={locked()}
                    onPress={() => void active()?.install()}
                  />
                </If>
              </View>
              <If when={props.embedded}>
                <Each of={descriptor() ? [descriptor()!] : []} key={(agent) => agent.agent_id}>
                  {(agent) => <ProviderModels agent={agent()} />}
                </Each>
              </If>
            </If>
          </View>
        </View>
      </If>
    </View>
  );
}
