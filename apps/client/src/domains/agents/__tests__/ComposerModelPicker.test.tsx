import { expect, open, test } from "nsh/test";

const origin = "http://127.0.0.1:47735";
const agents = [
  {
    agent_id: "codex",
    name: "Codex",
    availability: "available",
    models: [
      { model_id: "gpt-6-luna", name: "GPT-6 Luna" },
      { model_id: "gpt-6-astra", name: "GPT-6 Astra" },
    ],
    options: [
      { option_id: "reasoning_effort", name: "Reasoning", values: ["low", "high"] },
      { option_id: "speed", name: "Speed", values: ["standard", "fast"] },
    ],
  },
  { agent_id: "pi", name: "Pi", availability: "unavailable", models: [], options: [] },
];

test("Captain shows Choose model when the Host fallback runtime is unavailable", async () => {
  const fallback = {
    profile_id: null,
    configuration: { agent_id: "mistral-vibe", model: null, options: {} },
  };
  const catalogUrl = origin + "/v1/agents";
  const app = await open("../../../App.tsx", {
    platform: "linux",
    width: 1120,
    height: 760,
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [origin + "/v1/missions?view=board&limit=100"]: { body: { cards: [], next_cursor: null } },
      [origin + "/v1/plan"]: {
        body: { turns: [], models: { scoped: fallback, unscoped: fallback } },
      },
      [catalogUrl]: {
        body: {
          agents: [
            {
              agent_id: "mistral-vibe",
              name: "Mistral Vibe",
              availability: "unavailable",
              models: [],
              options: [],
            },
          ],
        },
      },
    },
  });
  await app.waitUntil(() => app.requests().some(({ url }) => url === catalogUrl));
  await app.waitFor("label:Model and runtime: Choose model");
  await app.press("label:Model and runtime: Choose model");
  await app.waitFor("role:tab[Mistral Vibe]");
  await app.press("role:tab[Mistral Vibe]");
  expect(app.enabled("role:option[Runtime default model]")).toBe(false);
  expect(app.shows("label:Model and runtime: Choose model")).toBe(true);
});

test("Captain sends the selected model and options and keeps a rejected draft", async () => {
  const initial = {
    profile_id: null,
    configuration: { agent_id: "codex", model: "gpt-6-astra", options: {} },
  };
  const app = await open("../../../App.tsx", {
    platform: "linux",
    width: 1120,
    height: 760,
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: {
        body: { turns: [], models: { scoped: initial, unscoped: initial } },
      },
      [origin + "/v1/plan/permission-mode"]: { body: { permission_mode: "accept_edits" } },
      ["PUT " + origin + "/v1/plan/permission-mode"]: (request) => ({
        body: { permission_mode: JSON.parse(request.body!).permission_mode },
      }),
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [origin + "/v1/missions?view=board&limit=100"]: { body: { cards: [], next_cursor: null } },
      [origin + "/v1/agents"]: { body: { agents } },
      [`POST ${origin}/v1/plan/turns`]: {
        status: 422,
        body: { code: "agent_selection_unavailable" },
      },
    },
  });
  await app.type("id:plan-message", "Keep this draft");
  await app.waitFor("label:Model and runtime: Codex · GPT-6 Astra");
  expect(app.texts()).toContain("GPT-6 Astra");
  expect(app.texts()).not.toContain("Codex · GPT-6 Astra");
  await app.press("label:Model and runtime: Codex · GPT-6 Astra");
  await app.waitFor("label:Search models");
  await app.type("label:Search models", "Luna");
  await app.waitFor("label:Favorite GPT-6 Luna");
  expect(app.shows("label:Favorite GPT-6 Astra")).toBe(false);
  await app.keyboard.press("enter");
  await app.waitFor("role:radio[High]");
  await app.press("role:radio[High]");
  await app.waitFor("label:Model and runtime: Codex · GPT-6 Luna High");
  await app.press("role:button[Fast]");
  expect(app.accessibility("role:button[Fast]")?.pressed).toBe("true");
  await app.press("label:Favorite GPT-6 Luna");
  await app.press("role:tab[Favorites]");
  await app.waitFor("label:Unfavorite GPT-6 Luna");
  await app.press("role:tab[Pi]");
  expect(app.enabled("role:option[Runtime default model]")).toBe(false);
  await app.keyboard.press("escape");
  await app.waitFor("label:Search models", { state: "gone" });
  expect(app.texts()).toContain("GPT-6 Luna High");
  expect(app.texts()).not.toContain("Codex · GPT-6 Luna High");
  await app.press("label:Model and runtime: Codex · GPT-6 Luna High");
  await app.waitFor("label:Search models");
  await app.press("label:Model and runtime: Codex · GPT-6 Luna High");
  await app.waitFor("label:Search models", { state: "gone" });
  await app.press("label:Model and runtime: Codex · GPT-6 Luna High");
  await app.waitFor("label:Search models");
  await app.press("label:Inbox");
  await app.waitFor("label:Search models", { state: "gone" });
  await app.press("label:Permissions");
  await app.waitFor("Ask for approval");
  expect(app.accessibility("label:Accept edits")?.selected).toBe(true);
  expect(app.enabled("label:Full access")).toBe(true);
  await app.press("label:Full access");
  await app.waitFor("Ask for approval", { state: "gone" });
  await app.waitUntil(() => !app.shows("Applying Full access…"));
  await app.press("label:Permissions");
  await app.waitFor("label:Full access");
  expect(app.accessibility("label:Full access")?.selected).toBe(true);
  await app.keyboard.press("escape");
  await app.waitFor("Ask for approval", { state: "gone" });
  expect(app.value("id:plan-message")).toBe("Keep this draft");
  await app.press("id:composer-send");
  await app.waitFor(
    "This model or its options are unavailable for Captain. Choose another model or use the Host default.",
  );
  expect(app.value("id:plan-message")).toBe("Keep this draft");
  const posts = app.requests().filter(({ method }) => method === "POST");
  expect(posts.length).toBe(1);
  expect(JSON.parse(posts[0].body!).agent_selection).toEqual({
    profile_id: null,
    configuration: {
      agent_id: "codex",
      model: "gpt-6-luna",
      options: { reasoning_effort: "high", speed: "fast" },
    },
  });
  await app.press("label:Model and runtime: Codex · GPT-6 Luna High");
  await app.waitFor("Reset model");
  await app.press("Reset model");
  await app.waitFor("label:Model and runtime: Codex · GPT-6 Astra");
});
