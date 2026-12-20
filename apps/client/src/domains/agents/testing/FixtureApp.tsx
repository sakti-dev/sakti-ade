// Standalone test entry only. No production import, disk/network permission or real Host.
import { mount, signal, Text, View } from "nsh";
import { ActionButton } from "~/shared/ui/plan-controls";
import { AgentPicker, AgentsSettings } from "../AgentPicker";
import { hostOrigin } from "~/shared/host/host-connection";
import { isInstallation, isProbe, type AgentInstallation } from "../installation-api";
import { isCatalog } from "../api";
import type {
  AgentCatalog,
  AgentDescriptor,
  AgentPreferences,
  AgentProfile,
  AgentSelection,
  ModelPreferences,
} from "../api";
import catalogFixture from "~/fixtures/protocol/agent/catalog.json";
import prefsFixture from "~/fixtures/protocol/agent/preferences.json";
import emptyFixture from "~/fixtures/protocol/agent/profiles-empty.json";
import profileFixture from "~/fixtures/protocol/agent/profile.json";
import staleFixture from "~/fixtures/protocol/agent/error-stale_revision.json";

import notInstalled from "~/fixtures/protocol/adapters/not-installed.json";
import installing from "~/fixtures/protocol/adapters/installing.json";
import failed from "~/fixtures/protocol/adapters/failed-update.json";
import auth from "~/fixtures/protocol/adapters/auth-required.json";
import policy from "~/fixtures/protocol/adapters/policy-unsupported.json";

function FixtureApp() {
  const page = signal<"home" | "picker" | "settings">("home"),
    chosen = signal<AgentSelection | null>(null);
  const writes = signal<{ path: string; body: string }[]>([]);
  let catalog: unknown = catalogFixture,
    profiles: AgentProfile[] = [...emptyFixture.profiles];
  let prefs: AgentPreferences = { ...prefsFixture },
    lose = false,
    stale = false;
  const adapterFixtures = signal(false);
  if (!isInstallation(notInstalled) || !isInstallation(installing) || !isInstallation(failed))
    throw new Error("Invalid adapter fixture");
  const managedId = "managed-fixture";
  const managedAgent: AgentDescriptor = {
    agent_id: managedId,
    name: "Managed fixture",
    availability: "unavailable",
    models: [],
    options: [],
  };
  const blank: AgentInstallation = { ...notInstalled, agent_id: managedId },
    running: AgentInstallation = { ...installing, agent_id: managedId },
    failure: AgentInstallation = { ...failed, agent_id: managedId };
  let installation = blank;
  const polling = signal(false);
  let finishPoll: (() => void) | undefined;
  let holdPoll = false;
  const savingRuntime = signal(false);
  let finishRuntimeSave: (() => void) | undefined;
  let holdRuntimeSave = false;
  let probe: unknown = auth,
    failOnRead = false,
    installOnRead = false,
    changeVersion = false,
    wrongReceipt = false;
  function enableAdapters() {
    adapterFixtures.set(true);
    prefs = {
      ...prefs,
      disabled_agent_ids: [...(prefs.disabled_agent_ids ?? []), managedId],
    };
    catalog = {
      agents: [
        ...catalogFixture.agents,
        { agent_id: "pi", name: "Pi", availability: "unavailable", models: [], options: [] },
        managedAgent,
      ],
    };
  }
  const installPath = "/v1/agents/" + managedId + "/installation",
    probePath = "/v1/agents/pi/probe";
  const completed = new Map<string, string>();
  const models = new Map<string, ModelPreferences>();
  function response(body: unknown, status = 200) {
    return new Response(JSON.stringify(body), {
      status,
      headers: { "Content-Type": "application/json" },
    });
  }
  globalThis.fetch = async (input, init) => {
    const url = String(input),
      method = init?.method ?? "GET";
    if (!url.startsWith(hostOrigin + "/v1/")) throw new Error("Unexpected test origin");
    const path = url.slice(hostOrigin.length);
    if (path.endsWith("/model-preferences")) {
      const previous = models.get(path) ?? {
        revision: 0,
        hidden: [],
        favorites: [],
        order: [],
        custom: [],
      };
      if (method === "GET") return response(previous);
      const requested = JSON.parse(String(init?.body));
      if (requested.revision !== previous.revision)
        return response({ code: "stale_revision" }, 409);
      const next = { ...requested, revision: previous.revision + 1 };
      models.set(path, next);
      return response(next);
    }
    if (method === "GET") {
      if (path === installPath) {
        if (holdPoll && installation.state === "installing") {
          holdPoll = false;
          await new Promise<void>((resolve) => {
            finishPoll = resolve;
            polling.set(true);
          });
          polling.set(false);
        }
        if (installOnRead && installation.state === "installing") {
          installOnRead = false;
          installation = {
            ...installation,
            state: "installed",
            active_version: installation.requested_version,
          };
        }
        if (failOnRead && installation.state === "installing") {
          installation = {
            ...failure,
            active_version: installation.active_version,
            request_id: installation.request_id,
          };
          failOnRead = false;
        }
        return response(installation);
      }
      if (path === "/v1/agents") return response(catalog);
      if (path === "/v1/agent-profiles") return response({ profiles });
      if (path === "/v1/agent-preferences") return response(prefs);
    }
    if (method === "POST" && path === probePath) {
      if (init?.body != null) throw new Error("Probe must not submit config or a prompt");
      writes.update((log) => [...log, { path, body: "" }]);
      if (isProbe(probe) && probe.status === "ready" && probe.catalog && isCatalog(catalog)) {
        const advertised = probe.catalog;
        catalog = {
          agents: catalog.agents.map((agent) => (agent.agent_id === "pi" ? advertised : agent)),
        };
      }
      return response(probe);
    }
    if (method === "POST" && path === "/v1/agents/" + managedId + "/probe") {
      writes.update((log) => [...log, { path, body: "" }]);
      const ready = installation.state === "installed";
      if (ready) managedAgent.availability = "available";
      return response({
        agent_id: managedId,
        status: ready ? "ready" : "unavailable",
        protocol_version: ready ? 1 : null,
        sign_in_hint: null,
        catalog: ready ? managedAgent : null,
      });
    }
    if (method === "POST" && path === "/v1/agents/mistral-vibe/probe") {
      if (init?.body != null) throw new Error("Probe must not submit config or a prompt");
      return response({
        agent_id: "mistral-vibe",
        status: "ready",
        protocol_version: 1,
        sign_in_hint: null,
        catalog: catalogFixture.agents[0],
      });
    }
    if (typeof init?.body !== "string") throw new Error("Expected JSON body");
    const body = init.body,
      payload = JSON.parse(body);
    writes.update((log) => [...log, { path, body }]);
    const replay = completed.get(payload.request_id);
    if (replay !== undefined && replay !== method + path + body)
      return response({ code: "request_id_conflict" }, 409);
    let result: Response;
    if (method === "POST" && path === installPath) {
      if (changeVersion && replay === undefined) {
        changeVersion = false;
        installation = { ...installation, requested_version: "0.0.37" };
        return response({ code: "registry_version_conflict" }, 409);
      }
      if (replay === undefined) {
        if (installation.state === "installing")
          return response({ code: "installation_in_progress" }, 409);
        if (payload.expected_version !== installation.requested_version)
          return response({ code: "registry_version_conflict" }, 409);
        installation = {
          ...running,
          requested_version: payload.expected_version,
          request_id: payload.request_id,
          active_version: installation.active_version,
        };
      }
      result = response(
        wrongReceipt
          ? { ...installation, request_id: "deadbeef-dead-4eef-abcd-123456789abc" }
          : installation,
        replay === undefined ? 202 : 200,
      );
      wrongReceipt = false;
    } else if (method === "POST" && path === "/v1/agent-preferences/selections") {
      if (replay === undefined) {
        const agent_id = payload.selection.configuration.agent_id;
        const prev = prefs.agents.find((a) => a.agent_id === agent_id);
        prefs = {
          ...prefs,
          revision: prefs.revision + 1,
          agents: [
            ...prefs.agents.filter((a) => a !== prev),
            {
              agent_id,
              pinned: prev?.pinned ?? false,
              explicit_selections: (prev?.explicit_selections ?? 0) + 1,
            },
          ],
        };
      }
      result = response(prefs);
    } else if (method === "PUT" && path === "/v1/agent-preferences") {
      if (stale) {
        stale = false;
        prefs = { ...prefs, revision: prefs.revision + 1 };
        return response(staleFixture, 409);
      }
      if (replay === undefined) {
        if (payload.expected_revision !== prefs.revision) return response(staleFixture, 409);
        if (payload.runtime_enablement) {
          const { agent_id, enabled } = payload.runtime_enablement;
          const next = new Set(prefs.disabled_agent_ids ?? []);
          if (enabled) next.delete(agent_id);
          else next.add(agent_id);
          prefs = { ...prefs, revision: prefs.revision + 1, disabled_agent_ids: [...next] };
        } else {
          prefs = {
            ...prefs,
            revision: prefs.revision + 1,
            default_selection: payload.default_selection,
            agents: payload.pinned_agent_ids.map((agent_id: string) => ({
              agent_id,
              pinned: true,
              explicit_selections: 0,
            })),
          };
        }
      }
      result = response(prefs);
      if (payload.runtime_enablement && holdRuntimeSave) {
        holdRuntimeSave = false;
        await new Promise<void>((resolve) => {
          finishRuntimeSave = resolve;
          savingRuntime.set(true);
        });
        savingRuntime.set(false);
      }
    } else throw new Error("Unexpected test route");
    completed.set(payload.request_id, method + path + body);
    if (lose) {
      lose = false;
      throw new Error("Response lost after commit");
    }
    return result;
  };
  function advanced() {
    const a = catalogFixture.agents[0];
    const next: AgentCatalog = {
      agents: [
        {
          ...a,
          availability: "available",
          models: [{ model_id: "test-model", name: "Fixture model" }],
          options: [{ option_id: "effort", name: "Effort", values: ["focused"] }],
        },
        { ...a, agent_id: "offline", name: "Offline runtime", availability: "unavailable" },
        { ...a, agent_id: "other", name: "Other runtime", availability: "unsupported" },
      ],
    };
    catalog = next;
  }
  return (
    <View class="flex-1 gap-2 bg-background p-2">
      <If when={page() === "home"}>
        <ActionButton
          label="Open picker"
          onPress={() => {
            chosen.set(null);
            page.set("picker");
          }}
        />
        <ActionButton label="Open settings" onPress={() => page.set("settings")} />
        <ActionButton
          label="Seed saved profile"
          onPress={() => {
            profiles = [profileFixture];
          }}
        />
        <ActionButton label="Advertise choices" onPress={advanced} />
        <ActionButton label="Use adapter fixtures" onPress={enableAdapters} />
        <ActionButton
          label="Fixture: start with Pi disabled"
          onPress={() => {
            prefs = { ...prefs, disabled_agent_ids: ["pi"] };
          }}
        />
      </If>
      <If when={page() === "picker"}>
        <AgentPicker value={chosen()} onChange={(s) => chosen.set(s)} />
      </If>
      <If when={page() === "settings"}>
        <AgentsSettings />
      </If>
      <If when={adapterFixtures()}>
        <ActionButton
          label="Fixture: hold next runtime save"
          onPress={() => {
            holdRuntimeSave = true;
          }}
        />
        <If when={savingRuntime()}>
          <ActionButton
            label="Fixture: release runtime save"
            onPress={() => finishRuntimeSave?.()}
          />
        </If>
        <ActionButton
          label="Fixture: hold next install poll"
          onPress={() => {
            holdPoll = true;
          }}
        />
        <If when={polling()}>
          <ActionButton label="Fixture: release install poll" onPress={() => finishPoll?.()} />
        </If>
        <ActionButton
          label="Fixture: managed prior version"
          onPress={() => {
            installation = { ...blank, state: "installed", active_version: failure.active_version };
          }}
        />
        <ActionButton
          label="Fixture: fail update"
          onPress={() => {
            failOnRead = true;
          }}
        />
        <ActionButton
          label="Fixture: finish installation"
          onPress={() => {
            installOnRead = true;
          }}
        />
        <ActionButton
          label="Fixture: unrelated receipt"
          onPress={() => {
            wrongReceipt = true;
          }}
        />
        <ActionButton
          label="Fixture: registry changed"
          onPress={() => {
            changeVersion = true;
          }}
        />
        <ActionButton
          label="Fixture: policy unsupported"
          onPress={() => {
            probe = policy;
          }}
        />
        <ActionButton
          label="Fixture: ready"
          onPress={() => {
            probe = {
              ...auth,
              status: "ready",
              sign_in_hint: null,
              catalog: {
                agent_id: "pi",
                name: "Pi",
                availability: "available",
                models: [{ model_id: "fixture-model", name: "Fixture model" }],
                options: [{ option_id: "effort", name: "Effort", values: ["focused"] }],
              },
            };
          }}
        />
      </If>
      <ActionButton label="Close view" onPress={() => page.set("home")} />
      <ActionButton
        label="Lose next response"
        onPress={() => {
          lose = true;
        }}
      />
      <ActionButton
        label="Concurrent settings edit"
        onPress={() => {
          stale = true;
        }}
      />
      <Text>{"Writes: " + JSON.stringify(writes())}</Text>
      <Text>{"Chosen: " + JSON.stringify(chosen())}</Text>
    </View>
  );
}
mount(FixtureApp);
