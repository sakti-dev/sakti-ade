// Standalone test entry only. No production import, disk/network permission or real Host.
import { mount, signal, Text, View } from "nsh";
import { ActionButton } from "../../ui/plan-controls";
import { AgentPicker, AgentsSettings } from "../AgentPicker";
import { hostOrigin } from "../../host-connection";
import type { AgentCatalog, AgentPreferences, AgentProfile, AgentSelection } from "../api";
import catalogFixture from "../../../../../tests/fixtures/protocol/agent/catalog.json";
import prefsFixture from "../../../../../tests/fixtures/protocol/agent/preferences.json";
import emptyFixture from "../../../../../tests/fixtures/protocol/agent/profiles-empty.json";
import profileFixture from "../../../../../tests/fixtures/protocol/agent/profile.json";
import staleFixture from "../../../../../tests/fixtures/protocol/agent/error-stale_revision.json";

function FixtureApp() {
  const page = signal<"home" | "picker" | "settings">("home"), chosen = signal<AgentSelection | null>(null);
  const writes = signal<{ path: string; body: string }[]>([]);
  let catalog: unknown = catalogFixture, profiles: AgentProfile[] = [...emptyFixture.profiles];
  let prefs: AgentPreferences = { ...prefsFixture }, lose = false, stale = false;
  const completed = new Map<string, string>();
  function response(body: unknown, status = 200) {
    return new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
  }
  globalThis.fetch = async (input, init) => {
    const url = String(input), method = init?.method ?? "GET";
    if (!url.startsWith(hostOrigin + "/v1/")) throw new Error("Unexpected test origin");
    const path = url.slice(hostOrigin.length);
    if (method === "GET") {
      if (path === "/v1/agents") return response(catalog);
      if (path === "/v1/agent-profiles") return response({ profiles });
      if (path === "/v1/agent-preferences") return response(prefs);
    }
    if (typeof init?.body !== "string") throw new Error("Expected JSON body");
    const body = init.body, payload = JSON.parse(body);
    writes.update(log => [...log, { path, body }]);
    const replay = completed.get(payload.request_id);
    if (replay !== undefined && replay !== method + path + body) return response({ code: "request_id_conflict" }, 409);
    let result: Response;
    if (method === "POST" && path === "/v1/agent-profiles") {
      const p = { ...profileFixture, name: payload.name, selection: payload.selection };
      if (replay === undefined) profiles = [...profiles, p];
      result = response(p, replay === undefined ? 201 : 200);
    } else if (method === "POST" && path === "/v1/agent-preferences/selections") {
      if (replay === undefined) {
        const agent_id = payload.selection.configuration.agent_id;
        const prev = prefs.agents.find(a => a.agent_id === agent_id);
        prefs = { ...prefs, revision: prefs.revision + 1, agents: [...prefs.agents.filter(a => a !== prev),
          { agent_id, pinned: prev?.pinned ?? false, explicit_selections: (prev?.explicit_selections ?? 0) + 1 }] };
      }
      result = response(prefs);
    } else if (method === "PUT" && path === "/v1/agent-preferences") {
      if (stale) { stale = false; prefs = { ...prefs, revision: prefs.revision + 1 }; return response(staleFixture, 409); }
      if (replay === undefined) prefs = { revision: prefs.revision + 1, default_selection: payload.default_selection,
        agents: payload.pinned_agent_ids.map((agent_id: string) => ({ agent_id, pinned: true, explicit_selections: 0 })) };
      result = response(prefs);
    } else throw new Error("Unexpected test route");
    completed.set(payload.request_id, method + path + body);
    if (lose) { lose = false; throw new Error("Response lost after commit"); }
    return result;
  };
  function advanced() {
    const a = catalogFixture.agents[0];
    const next: AgentCatalog = { agents: [
      { ...a, availability: "available", models: [{ model_id: "test-model", name: "Fixture model" }],
        options: [{ option_id: "effort", name: "Effort", values: ["focused"] }] },
      { ...a, agent_id: "offline", name: "Offline runtime", availability: "unavailable" },
      { ...a, agent_id: "other", name: "Other runtime", availability: "unsupported" },
    ] };
    catalog = next;
  }
  return <View class="flex-1 gap-2 bg-background p-2">
    <If when={page() === "home"}>
      <ActionButton label="Open picker" onPress={() => { chosen.set(null); page.set("picker"); }} />
      <ActionButton label="Open settings" onPress={() => page.set("settings")} />
      <ActionButton label="Advertise choices" onPress={advanced} />
    </If>
    <If when={page() === "picker"}><AgentPicker value={chosen()} onChange={s => chosen.set(s)} /></If>
    <If when={page() === "settings"}><AgentsSettings /></If>
    <ActionButton label="Close view" onPress={() => page.set("home")} />
    <ActionButton label="Lose next response" onPress={() => { lose = true; }} />
    <ActionButton label="Concurrent settings edit" onPress={() => { stale = true; }} />
    <Text>{"Writes: " + JSON.stringify(writes())}</Text>
    <Text>{"Chosen: " + JSON.stringify(chosen())}</Text>
  </View>;
}
mount(FixtureApp);
