import { expect, open, test, type App } from "nsh/test";
import { isCatalog, isConfiguration, isPreferences, isProfiles, isSelection, issue, profileName, ranked } from "./src/agents/api";
import catalog from "../../tests/fixtures/protocol/agent/catalog.json";
import noAgents from "../../tests/fixtures/protocol/agent/catalog-empty.json";
import fresh from "../../tests/fixtures/protocol/agent/preferences.json";
import empty from "../../tests/fixtures/protocol/agent/profiles-empty.json";
import saved from "../../tests/fixtures/protocol/agent/profile.json";
import create from "../../tests/fixtures/protocol/agent/create-profile.json";
import pick from "../../tests/fixtures/protocol/agent/explicit-selection.json";
import update from "../../tests/fixtures/protocol/agent/update-preferences.json";

const entry = "./src/agents/testing/FixtureApp.tsx";
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
const root = { platform: "linux" as const, width: 900, height: 1100, reducedMotion: true };
function writes(app: App): { path: string; body: string }[] {
  return JSON.parse(app.texts().find(t => t.startsWith("Writes: "))!.slice(8));
}
async function choose(app: App, control: string, title: string) {
  await app.press("label:" + control); await app.press(title);
}
async function startPicker(app: App) {
  await app.press("Open picker"); await app.waitFor("No agent override");
  await app.press("Choose agent"); await choose(app, "Runtime", "Mistral Vibe · available");
}

test("frozen catalogs, profiles and preferences require keys, normalized UUIDs, bounded and unique values", () => {
  expect(isCatalog(noAgents) && isCatalog(catalog) && isProfiles(empty) && isPreferences(fresh)).toBe(true);
  expect(isSelection(pick.selection) && isConfiguration(create.selection)).toBe(true);
  expect(isSelection({ configuration: saved.selection })).toBe(false);
  expect(isConfiguration({ agent_id: "mistral-vibe", options: {} })).toBe(false);
  expect(isProfiles({ profiles: [{ ...saved, profile_id: saved.profile_id.replace("-4111-", "-1111-") }] })).toBe(false);
  expect(isProfiles({ profiles: [saved, saved] })).toBe(false);
  expect(isPreferences({ revision: 0, agents: [] })).toBe(false);
  expect(isPreferences({ ...fresh, revision: 2 ** 32 })).toBe(false);
  expect(isCatalog({ agents: [{ ...catalog.agents[0], availability: "logged_in" }] })).toBe(false);
  expect(isCatalog({ agents: [{ ...catalog.agents[0], options: [{ option_id: "x", name: "X", values: [] }] }] })).toBe(false);
  expect(isConfiguration({ ...saved.selection, options: { x: "界".repeat(86) } })).toBe(false);
  expect(profileName("界".repeat(43)) || profileName("a\nb")).toBe(false);
});

test("host catalog controls choices and provenance; pinned then count then stable ID, never an implicit default", () => {
  if (!isCatalog(catalog)) throw new Error("Invalid fixture");
  const a = catalog.agents[0];
  const data = { catalog: { agents: [a, { ...a, agent_id: "beta" }, { ...a, agent_id: "alpha" }, { ...a, agent_id: "pin" }] },
    profiles: { profiles: [saved] }, preferences: { ...fresh, agents: [
      { agent_id: "beta", pinned: false, explicit_selections: 2 }, { agent_id: "alpha", pinned: false, explicit_selections: 2 },
      { agent_id: "pin", pinned: true, explicit_selections: 0 },
    ] } };
  expect(ranked(data).map(x => x.agent_id)).toEqual(["pin", "alpha", "beta", "mistral-vibe"]);
  expect(data.preferences.default_selection).toBe(null);
  expect(issue(data, { configuration: saved.selection, profile_id: saved.profile_id }, true)).toBe(null);
  expect(issue(data, { ...pick.selection, configuration: { ...saved.selection, model: "guessed" } }, true)).toBe("unsupported_configuration");
  expect(issue(data, { ...pick.selection, configuration: { ...saved.selection, options: { guessed: "true" } } }, true)).toBe("unsupported_configuration");
  expect(issue(data, { configuration: { ...saved.selection, agent_id: "beta" }, profile_id: saved.profile_id }, true)).toBe("profile_mismatch");
});

test("zero profiles: defaults need no setup; losing a committed response reuses the same ID and body", async () => {
  const app = await open(entry, root);
  await startPicker(app);
  await app.waitFor("Runtime defaults only. No model or options advertised.");
  expect(writes(app)).toEqual([]);
  await app.press("Lose next response"); await app.press("Use selection");
  await app.waitFor("Could not confirm this action. Retry the same request.");
  await app.press("Retry same action");
  await app.waitFor("Selected: Mistral Vibe · Runtime default model");
  const log = writes(app), first = JSON.parse(log[0].body);
  expect(log.length).toBe(2); expect(log[1]).toEqual(log[0]);
  expect(log[0].path).toBe("/v1/agent-preferences/selections");
  expect(uuid.test(first.request_id)).toBe(true); expect(first.selection).toEqual(pick.selection);
  await app.press("Choose agent"); await choose(app, "Runtime", "Use Host default"); await app.press("Use selection");
  await app.waitFor("No agent override"); expect(writes(app).length).toBe(2);
});

test("save as profile is optional, reopens from Host data, and selection records frozen provenance", async () => {
  const app = await open(entry, root);
  await startPicker(app); await app.press("Save as profile");
  await app.type("label:Profile name", saved.name);
  await app.press("Lose next response"); await app.press("Save profile"); await app.waitFor("Retry same action");
  await app.press("Retry same action"); await app.waitFor("Profile saved: " + saved.name);
  const first = writes(app); expect(first.length).toBe(2); expect(first[1]).toEqual(first[0]);
  const body = JSON.parse(first[0].body); expect({ ...body, request_id: create.request_id }).toEqual(create);
  await app.press("Close view"); await app.press("Open picker"); await app.waitFor("No agent override"); await app.press("Choose agent");
  await choose(app, "Saved profile", saved.name + " · " + saved.selection.agent_id);
  await app.press("Use selection"); await app.waitFor("Selected: Mistral Vibe · Runtime default model · Profile: " + saved.name);
  const last = writes(app); expect(last.length).toBe(3);
  expect(JSON.parse(last[2].body).selection).toEqual({ configuration: saved.selection, profile_id: saved.profile_id });
});

test("advanced fields only offer advertised choices; supported but unavailable is not executable", async () => {
  const app = await open(entry, root); await app.press("Advertise choices"); await startPicker(app);
  expect(app.texts().some(t => t.startsWith("Model:"))).toBe(false);
  await app.press("Advanced choices"); await choose(app, "Model", "Fixture model"); await choose(app, "Effort", "focused");
  await app.waitFor("Draft: Mistral Vibe · test-model · effort: focused");
  await choose(app, "Runtime", "Offline runtime · unavailable");
  await app.waitFor("This agent is unavailable on this Host."); expect(app.enabled("Use selection")).toBe(false);
  expect(app.enabled("Save as profile")).toBe(true); expect(writes(app)).toEqual([]);
});

test("settings replace only explicit defaults and pins; conflicts require a fresh review", async () => {
  const app = await open(entry, root); await app.press("Open settings"); await app.waitFor("Explicit default: Not set");
  await choose(app, "Change pin", "Pin Mistral Vibe"); await app.waitFor("Preferences saved.");
  await app.press("Edit default"); await choose(app, "Runtime", "Mistral Vibe · available · pinned");
  await app.press("Lose next response"); await app.press("Save default"); await app.waitFor("Retry same action");
  await app.press("Retry same action"); await app.waitFor("Explicit default: Mistral Vibe · Runtime default model");
  const log = writes(app); expect(log.length).toBe(3); expect(log[2]).toEqual(log[1]);
  expect(log.every(w => w.path === "/v1/agent-preferences")).toBe(true);
  expect({ ...JSON.parse(log[1].body), request_id: update.request_id }).toEqual({ ...update, expected_revision: 1 });
  await app.press("Concurrent settings edit"); await choose(app, "Change pin", "Unpin Mistral Vibe");
  await app.waitFor("Preferences changed. Reload and review them before saving."); await app.press("Reload agents");
  await app.waitFor("Explicit default: Mistral Vibe · Runtime default model");
  await app.press("Close view"); await app.press("Open picker"); await app.waitFor("Using default: Mistral Vibe · Runtime default model");
  expect(writes(app).length).toBe(4);
});
