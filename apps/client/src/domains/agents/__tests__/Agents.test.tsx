import { expect, open, test, type App } from "nsh/test";
import {
  isCatalog,
  isConfiguration,
  isPreferences,
  isProfiles,
  isSelection,
  issue,
  profileName,
  ranked,
} from "../api";
import catalog from "~/fixtures/protocol/agent/catalog.json";
import noAgents from "~/fixtures/protocol/agent/catalog-empty.json";
import fresh from "~/fixtures/protocol/agent/preferences.json";
import empty from "~/fixtures/protocol/agent/profiles-empty.json";
import saved from "~/fixtures/protocol/agent/profile.json";
import create from "~/fixtures/protocol/agent/create-profile.json";
import pick from "~/fixtures/protocol/agent/explicit-selection.json";
import update from "~/fixtures/protocol/agent/update-preferences.json";

import { isInstallation, isProbe } from "../installation-api";
import notInstalled from "~/fixtures/protocol/adapters/not-installed.json";
import installing from "~/fixtures/protocol/adapters/installing.json";
import failedUpdate from "~/fixtures/protocol/adapters/failed-update.json";
import authRequired from "~/fixtures/protocol/adapters/auth-required.json";
import unsupportedPolicy from "~/fixtures/protocol/adapters/policy-unsupported.json";
import installRequest from "~/fixtures/protocol/adapters/install.json";

const entry = "../testing/FixtureApp.tsx";
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
const root = { platform: "linux" as const, width: 900, height: 1100, reducedMotion: true };
function writes(app: App): { path: string; body: string }[] {
  return JSON.parse(
    app
      .texts()
      .find((t) => t.startsWith("Writes: "))!
      .slice(8),
  );
}
async function choose(app: App, control: string, title: string) {
  await app.press("label:" + control);
  await app.press(title);
}
async function startPicker(app: App) {
  await app.press("Open picker");
  await app.waitFor("No agent override");
  await app.press("Choose agent");
  await choose(app, "Runtime", "Mistral Vibe · available");
}

test("frozen catalogs, profiles and preferences require keys, normalized UUIDs, bounded and unique values", () => {
  expect(
    isCatalog(noAgents) && isCatalog(catalog) && isProfiles(empty) && isPreferences(fresh),
  ).toBe(true);
  expect(isSelection(pick.selection) && isConfiguration(create.selection)).toBe(true);
  expect(isSelection({ configuration: saved.selection })).toBe(false);
  expect(isConfiguration({ agent_id: "mistral-vibe", options: {} })).toBe(false);
  expect(
    isProfiles({
      profiles: [{ ...saved, profile_id: saved.profile_id.replace("-4111-", "-1111-") }],
    }),
  ).toBe(false);
  expect(isProfiles({ profiles: [saved, saved] })).toBe(false);
  expect(isPreferences({ revision: 0, agents: [] })).toBe(false);
  expect(isPreferences({ ...fresh, revision: 2 ** 32 })).toBe(false);
  expect(isCatalog({ agents: [{ ...catalog.agents[0], availability: "logged_in" }] })).toBe(false);
  expect(
    isCatalog({
      agents: [{ ...catalog.agents[0], options: [{ option_id: "x", name: "X", values: [] }] }],
    }),
  ).toBe(false);
  expect(isConfiguration({ ...saved.selection, options: { x: "界".repeat(86) } })).toBe(false);
  expect(profileName("界".repeat(43)) || profileName("a\nb")).toBe(false);
});

test("host catalog controls choices and provenance; pinned then count then stable ID, never an implicit default", () => {
  if (!isCatalog(catalog)) throw new Error("Invalid fixture");
  const a = catalog.agents[0];
  const data = {
    catalog: {
      agents: [
        a,
        { ...a, agent_id: "beta" },
        { ...a, agent_id: "alpha" },
        { ...a, agent_id: "pin" },
      ],
    },
    profiles: { profiles: [saved] },
    preferences: {
      ...fresh,
      agents: [
        { agent_id: "beta", pinned: false, explicit_selections: 2 },
        { agent_id: "alpha", pinned: false, explicit_selections: 2 },
        { agent_id: "pin", pinned: true, explicit_selections: 0 },
      ],
    },
  };
  expect(ranked(data).map((x) => x.agent_id)).toEqual(["pin", "alpha", "beta", "mistral-vibe"]);
  expect(data.preferences.default_selection).toBe(null);
  expect(issue(data, { configuration: saved.selection, profile_id: saved.profile_id }, true)).toBe(
    null,
  );
  expect(
    issue(
      data,
      { ...pick.selection, configuration: { ...saved.selection, model: "guessed" } },
      true,
    ),
  ).toBe("unsupported_configuration");
  expect(
    issue(
      data,
      { ...pick.selection, configuration: { ...saved.selection, options: { guessed: "true" } } },
      true,
    ),
  ).toBe("unsupported_configuration");
  expect(
    issue(
      data,
      { configuration: { ...saved.selection, agent_id: "beta" }, profile_id: saved.profile_id },
      true,
    ),
  ).toBe("profile_mismatch");
});

test("zero profiles: defaults need no setup; losing a committed response reuses the same ID and body", async () => {
  const app = await open(entry, root);
  await startPicker(app);
  await app.waitFor("Runtime defaults only. No model or options advertised.");
  expect(writes(app)).toEqual([]);
  await app.press("Lose next response");
  await app.press("Use selection");
  await app.waitFor("Could not confirm this action. Retry the same request.");
  await app.press("Retry same action");
  await app.waitFor("Selected: Mistral Vibe · Runtime default model");
  const log = writes(app),
    first = JSON.parse(log[0].body);
  expect(log.length).toBe(2);
  expect(log[1]).toEqual(log[0]);
  expect(log[0].path).toBe("/v1/agent-preferences/selections");
  expect(uuid.test(first.request_id)).toBe(true);
  expect(first.selection).toEqual(pick.selection);
  await app.press("Choose agent");
  await choose(app, "Runtime", "Use Host default");
  await app.press("Use selection");
  await app.waitFor("No agent override");
  expect(writes(app).length).toBe(2);
});

test("existing Host profiles remain selectable and record frozen provenance", async () => {
  const app = await open(entry, root);
  await app.press("Seed saved profile");
  await startPicker(app);
  expect(app.shows("Save as profile")).toBe(false);
  await choose(app, "Saved profile", saved.name + " · " + saved.selection.agent_id);
  await app.press("Use selection");
  await app.waitFor("Selected: Mistral Vibe · Runtime default model · Profile: " + saved.name);
  const last = writes(app);
  expect(last.length).toBe(1);
  expect(JSON.parse(last[0].body).selection).toEqual({
    configuration: saved.selection,
    profile_id: saved.profile_id,
  });
});

test("advanced fields only offer advertised choices; supported but unavailable is not executable", async () => {
  const app = await open(entry, root);
  await app.press("Advertise choices");
  await startPicker(app);
  expect(app.texts().some((t) => t.startsWith("Model:"))).toBe(false);
  await app.press("Advanced choices");
  await choose(app, "Model", "Fixture model");
  await choose(app, "Effort", "focused");
  await app.waitFor("Draft: Mistral Vibe · test-model · effort: focused");
  await choose(app, "Runtime", "Offline runtime · unavailable");
  await app.waitFor("This agent is unavailable on this Host.");
  expect(app.enabled("Use selection")).toBe(false);
  expect(app.shows("Save as profile")).toBe(false);
  expect(writes(app)).toEqual([]);
});

test("settings replace only explicit defaults and pins; conflicts require a fresh review", async () => {
  const app = await open(entry, root);
  await app.press("Open settings");
  await app.waitFor("label:Model and runtime: Choose model");
  expect(app.shows("Save default")).toBe(false);
  expect(app.shows("Cancel")).toBe(false);
  await choose(app, "Change pin", "Pin Mistral Vibe");
  await app.waitFor("Preferences saved.");
  await app.press("Lose next response");
  await chooseDefaultRuntime(app);
  await app.waitFor("Retry same action");
  await app.press("Retry same action");
  await app.waitFor("label:Model and runtime: Mistral Vibe · Runtime default model");
  const log = writes(app);
  expect(log.length).toBe(3);
  expect(log[2]).toEqual(log[1]);
  expect(log.every((w) => w.path === "/v1/agent-preferences")).toBe(true);
  expect({ ...JSON.parse(log[1].body), request_id: update.request_id }).toEqual({
    ...update,
    expected_revision: 1,
  });
  await app.press("Concurrent settings edit");
  await choose(app, "Change pin", "Unpin Mistral Vibe");
  await app.waitFor("Preferences changed. Reload and review them before saving.");
  await app.press("Reload agents");
  await app.waitFor("label:Model and runtime: Mistral Vibe · Runtime default model");
  await app.press("Close view");
  await app.press("Open picker");
  await app.waitFor("Using default: Mistral Vibe · Runtime default model");
  expect(writes(app).length).toBe(4);
});

test("Settings model button shows the runtime, model and effort", async () => {
  const app = await open(entry, root);
  await app.press("Advertise choices");
  await app.press("Open settings");
  await app.press("label:Model and runtime: Choose model");
  await app.press("role:option[Fixture model]");
  await app.press("role:radio[Focused]");
  await app.keyboard.press("escape");
  await app.waitFor("Preferences saved.");
  const label = "Mistral Vibe · Fixture model · Focused";
  expect(app.texts()).toContain(label);
  expect(app.layout("label:Model and runtime: " + label)!.width).toBeGreaterThan(208);
});

async function chooseDefaultRuntime(app: App) {
  const before = writes(app).length;
  await app.press("label:Model and runtime: Choose model");
  await app.waitFor("label:Search models");
  await app.press("role:tab[Mistral Vibe]");
  await app.press("role:option[Runtime default model]");
  expect(writes(app).length).toBe(before);
  await app.keyboard.press("escape");
}

async function manageRuntime(app: App, name: string, settings = false, previousVersion = false) {
  await app.press("Use adapter fixtures");
  if (previousVersion) await app.press("Fixture: managed prior version");
  await app.press(settings ? "Open settings" : "Open picker");
  if (settings) {
    await app.press("label:Manage " + name);
  } else {
    await app.press("Runtime setup");
    await choose(app, "Runtime to manage", name);
  }
  await app.waitFor(
    name === "Pi" ? "Uses Pi CLI installed on the Host." : "Registry version: 0.0.36",
  );
}

test("a runtime switch persists across Settings reopen and keeps a disabled default visible", async () => {
  const app = await open(entry, root);
  await app.press("Open settings");
  await chooseDefaultRuntime(app);
  await app.waitFor("Preferences saved.");
  const toggle = "role:switch[Enable Mistral Vibe]";
  await app.press(toggle);
  await app.waitFor("Your default runtime is disabled. Choose a replacement or enable it again.");
  expect(app.accessibility(toggle)?.checked).toBe("false");
  await app.press("Close view");
  await app.press("Open settings");
  await app.waitFor(toggle);
  expect(app.accessibility(toggle)?.checked).toBe("false");
  await app.press(toggle);
  await app.waitFor("Runtime enabled.");
  expect(app.accessibility(toggle)?.checked).toBe("true");
});

test("turning on Pi checks the installed CLI without submitting an installation", async () => {
  const app = await open(entry, root);
  await manageRuntime(app, "Pi", true);
  const toggle = "role:switch[Enable Pi]";
  expect(app.accessibility(toggle)?.checked).toBe("false");
  expect(app.shows("Refresh installation status")).toBe(false);
  await app.press(toggle);
  await app.waitFor(authRequired.sign_in_hint);
  expect(app.accessibility(toggle)?.checked).toBe("false");

  await app.press("Fixture: ready");
  await app.press(toggle);
  await app.waitFor("Ready for read-only requests. No model prompt was sent.");
  expect(app.accessibility(toggle)?.checked).toBe("true");
  expect(writes(app).map((entry) => entry.path)).toEqual([
    "/v1/agents/pi/probe",
    "/v1/agents/pi/probe",
  ]);
});

test("Providers edits model visibility, favorites, order, and custom IDs for the shared picker", async () => {
  const app = await open(entry, root);
  await app.press("Advertise choices");
  await app.press("Open settings");
  await app.waitFor("Add custom model");
  await app.press("Add custom model");
  await app.type("label:Model ID", "hosted/custom");
  await app.press("role:button[Add]");
  await app.waitFor("label:Show hosted/custom in picker");
  await app.press("label:Move hosted/custom up");
  await app.waitUntil(
    () => app.texts().indexOf("hosted/custom") < app.texts().indexOf("Fixture model"),
  );
  await app.press("label:Favorite hosted/custom");
  await app.waitFor("label:Unfavorite hosted/custom");
  await app.press("label:Show Fixture model in picker");
  await app.waitFor("Hidden from picker");
  await app.press("Close view");
  await app.press("Open settings");
  await app.waitFor("label:Unfavorite hosted/custom");
  await app.press("label:Model and runtime: Choose model");
  await app.press("role:tab[Mistral Vibe]");
  await app.waitFor("role:option[hosted/custom]");
  expect(app.shows("role:option[Fixture model]")).toBe(false);
});

test("runtime enablement checks the switch immediately and keeps the panel steady during install polling", async () => {
  const app = await open(entry, root);
  await manageRuntime(app, "Managed fixture", true);
  const toggle = "role:switch[Enable Managed fixture]";
  expect(app.accessibility(toggle)?.checked).toBe("false");
  await app.press("Fixture: hold next install poll");
  await app.press(toggle);
  await app.waitFor("Installing version 0.0.36…");
  expect(app.accessibility(toggle)?.checked).toBe("true");
  expect(app.enabled(toggle)).toBe(false);
  await app.waitFor("Fixture: release install poll");
  expect(app.shows("Reading installation status…")).toBe(false);
  expect(app.shows("Enabling runtime…")).toBe(true);
  expect(app.accessibility(toggle)?.checked).toBe("true");
  await app.press("Fixture: fail update");
  await app.press("Fixture: release install poll");
  await app.waitFor("Installation failed. The download did not match its checksum.");
  expect(app.accessibility(toggle)?.checked).toBe("false");
  expect(app.shows("Enabling runtime…")).toBe(false);
  await app.press("Fixture: finish installation");
  await app.press(toggle);
  await app.waitFor("Ready for read-only requests. No model prompt was sent.");
  expect(app.accessibility(toggle)?.checked).toBe("true");
});

test("two runtimes enable independently and save against successive revisions", async () => {
  const app = await open(entry, root);
  await app.press("Fixture: start with Pi disabled");
  await manageRuntime(app, "Managed fixture", true);
  const toggle = "role:switch[Enable Managed fixture]";
  await app.press("Fixture: hold next install poll");
  await app.press(toggle);
  await app.waitFor("Fixture: release install poll");

  await app.press("label:Manage Pi");
  await app.waitFor("Uses Pi CLI installed on the Host.");
  expect(app.shows("Enabling…")).toBe(true);
  expect(app.shows("Enabling runtime…")).toBe(false);

  const pi = "role:switch[Enable Pi]";
  expect(app.enabled(pi)).toBe(true);
  await app.press("Fixture: ready");
  await app.press("Fixture: hold next runtime save");
  await app.press(pi);
  await app.waitFor("Fixture: release runtime save");
  await app.press("Fixture: finish installation");
  await app.press("Fixture: release install poll");
  await app.waitUntil(
    () =>
      writes(app).filter(({ path }) => path === "/v1/agents/managed-fixture/probe").length === 2,
  );
  expect(writes(app).filter(({ path }) => path === "/v1/agent-preferences").length).toBe(1);
  await app.press("Fixture: release runtime save");
  await app.waitUntil(
    () => writes(app).filter(({ path }) => path === "/v1/agent-preferences").length === 2,
  );
  await app.waitFor("Runtime enabled.");
  await app.waitFor("Uses Pi CLI installed on the Host.");
  expect(app.shows("Enabling…")).toBe(false);

  await app.press("label:Manage Managed fixture");
  await app.waitFor("Ready for read-only requests. No model prompt was sent.");
  expect(app.accessibility(toggle)?.checked).toBe("true");
  expect(
    writes(app).filter(({ path }) => path === "/v1/agents/managed-fixture/installation").length,
  ).toBe(1);
  expect(writes(app).filter(({ path }) => path === "/v1/agents/managed-fixture/probe").length).toBe(
    2,
  );
  const [first, second] = writes(app)
    .filter(({ path }) => path === "/v1/agent-preferences")
    .map(({ body }) => JSON.parse(body));
  expect(first.runtime_enablement).toEqual({ agent_id: "pi", enabled: true });
  expect(second.runtime_enablement).toEqual({ agent_id: "managed-fixture", enabled: true });
  expect(second.expected_revision).toBe(first.expected_revision + 1);
});

test("adapter fixtures require explicit nulls, coherent installation states and scoped preflight data", () => {
  expect(
    isInstallation(notInstalled) && isInstallation(installing) && isInstallation(failedUpdate),
  ).toBe(true);
  expect(isProbe(authRequired) && isProbe(unsupportedPolicy)).toBe(true);
  const { active_version: _old, ...missingActive } = failedUpdate;
  expect(isInstallation(missingActive)).toBe(false);
  expect(isInstallation({ ...installing, error_code: "interrupted" })).toBe(false);
  expect(isInstallation({ ...failedUpdate, error_code: "raw stderr" })).toBe(false);
  expect(isInstallation({ ...failedUpdate, request_id: "missing" })).toBe(false);
  expect(isInstallation({ ...notInstalled, state: "installed" })).toBe(false);
  expect(isProbe({ ...authRequired, status: "ready" })).toBe(false);
  expect(isProbe({ ...authRequired, protocol_version: 0 })).toBe(false);
  expect(isProbe({ ...authRequired, sign_in_hint: "first line\nsecret" })).toBe(false);
  expect(isProbe({ ...unsupportedPolicy, catalog: catalog.agents[0] })).toBe(false);
  expect(isProbe({ ...unsupportedPolicy, sign_in_hint: undefined })).toBe(false);
});

test("install is explicit, a lost response replays the reviewed ID, and a failed update keeps the active version", async () => {
  const app = await open(entry, root);
  await app.setColorScheme("dark");
  await manageRuntime(app, "Managed fixture", false, true);
  await app.waitFor("Active managed version: 0.0.35");
  expect(writes(app)).toEqual([]);
  await app.press("Lose next response");
  await app.press("Install Managed fixture 0.0.36");
  await app.waitFor("Retry same installation");
  await app.press("Retry same installation");
  await app.waitFor("Installing version 0.0.36…");
  expect(app.shows("Install Managed fixture 0.0.36")).toBe(false);
  expect(app.enabled("Check Managed fixture")).toBe(false);
  const log = writes(app);
  expect(log.length).toBe(2);
  expect(log[1]).toEqual(log[0]);
  expect(log[0].path).toBe("/v1/agents/managed-fixture/installation");
  const request = JSON.parse(log[0].body);
  expect(uuid.test(request.request_id)).toBe(true);
  expect({ ...request, request_id: installRequest.request_id }).toEqual(installRequest);
  await app.press("Fixture: fail update");
  await app.waitFor("Installation failed. The download did not match its checksum.");
  await app.waitFor("Active managed version: 0.0.35");
  await app.press("Close view");
  await app.press("Open picker");
  await app.press("Runtime setup");
  await choose(app, "Runtime to manage", "Managed fixture");
  await app.waitFor("Active managed version: 0.0.35");
  expect(writes(app)).toEqual(log);
  expect(app.openedUrls()).toEqual([]);
});

test("a changed registry pin needs a fresh review and a new deliberate action", async () => {
  const app = await open(entry, root);
  await manageRuntime(app, "Managed fixture");
  await app.press("Fixture: registry changed");
  await app.press("Install Managed fixture 0.0.36");
  await app.waitFor("The registry version changed. Refresh and review the new version.");
  expect(app.shows("Install Managed fixture 0.0.36")).toBe(false);
  await app.press("Refresh installation status");
  await app.waitFor("Install Managed fixture 0.0.37");
  expect(writes(app).length).toBe(1);
  await app.press("Install Managed fixture 0.0.37");
  await app.waitFor("Installing version 0.0.37…");
  const [first, second] = writes(app).map((w) => JSON.parse(w.body));
  expect(second.expected_version).toBe("0.0.37");
  expect(first.request_id === second.request_id).toBe(false);
});

test("probe shows auth, policy and exact advertised choices; neither probe nor setup selects a runtime or starts login", async () => {
  const app = await open(entry, root);
  await app.setColorScheme("light");
  await manageRuntime(app, "Pi");
  await app.press("label:Runtime to manage");
  await app.keyboard.press("escape");
  await app.waitFor("Runtime to manage: Pi");
  expect(writes(app)).toEqual([]);
  await app.press("Check Pi");
  await app.waitFor(authRequired.sign_in_hint);
  await app.press("Fixture: policy unsupported");
  await app.press("Check Pi");
  await app.waitFor("This runtime cannot enforce no-tools mode. Choose a different runtime.");
  expect(app.texts().includes(authRequired.sign_in_hint)).toBe(false);
  expect(writes(app).every((w) => w.path === "/v1/agents/pi/probe" && w.body === "")).toBe(true);
  await app.press("Fixture: ready");
  await app.press("Check Pi");
  await app.waitFor("Ready for read-only requests. No model prompt was sent.");
  await app.press("Close runtime setup");
  await app.waitFor("No agent override");
  await app.press("Choose agent");
  await choose(app, "Runtime", "Pi · available");
  await app.press("Advanced choices");
  await choose(app, "Model", "Fixture model");
  await choose(app, "Effort", "focused");
  await app.press("Use selection");
  await app.waitFor("Selected: Pi · fixture-model · effort: focused");
  const log = writes(app);
  expect(log.length).toBe(4);
  expect(JSON.parse(log[3].body).selection).toEqual({
    configuration: { agent_id: "pi", model: "fixture-model", options: { effort: "focused" } },
    profile_id: null,
  });
  expect(app.openedUrls()).toEqual([]);
});

test("an uncorrelated accepted response cannot confirm an install; refresh recovers it without posting again", async () => {
  const app = await open(entry, root);
  await manageRuntime(app, "Managed fixture");
  await app.press("Fixture: unrelated receipt");
  await app.press("Install Managed fixture 0.0.36");
  await app.waitFor("Retry same installation");
  await app.press("Refresh installation status");
  await app.waitFor("Installing version 0.0.36…");
  expect(app.shows("Retry same installation")).toBe(false);
  expect(writes(app).length).toBe(1);
});
