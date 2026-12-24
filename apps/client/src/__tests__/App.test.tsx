import { expect, open, test } from "nsh/test";
import linkedTurn from "~/fixtures/protocol/exploration/scoped-turn.json";
import legacyTurn from "~/fixtures/protocol/exploration/legacy-turn.json";
import unlinkedTurn from "~/fixtures/protocol/exploration/unscoped-turn.json";

const healthUrl = "http://127.0.0.1:47735/v1/health";
const planUrl = "http://127.0.0.1:47735/v1/plan";
const turnsUrl = planUrl + "/turns";
const projectsUrl = "http://127.0.0.1:47735/v1/projects";
const boardUrl = "http://127.0.0.1:47735/v1/missions?view=board&limit=100";
const emptyRegistry = { body: { projects: [] } };
const input = "id:plan-message";
const id = "eb03fdb1-9449-4e94-8808-21b6725767ad";
const empty = { body: { turns: [] } };
const healthy = { body: { protocol_version: 1, status: "ok" } };
const onboardingDescription =
  "Set up your project for Sakti. Create or update AGENTS.md to guide coding agents, configure project scripts, and choose workflow skills. You’ll review the draft before Sakti saves it.";

test("opening a prepared onboarding Mission starts it and streams its reply", async () => {
  const project = { project_id: id, name: "API", root_path: "/repo/api" };
  const projectUrl = `${projectsUrl}/${id}/onboarding`;
  const missionId = "bc7afa0f-ba0a-47d0-99ce-ad902caec0de";
  const missionUrl = "http://127.0.0.1:47735/v1/missions/" + missionId;
  const actions: { permission_mode?: string }[] = [];
  let reply = "I found the API entry point.";
  let finished = false;
  const status = () => ({
    mission_id: missionId,
    has_agents: false,
    has_config: true,
    changes: { token: "clean-snapshot", entries: [], can_commit: false },
    session: actions.length
      ? {
          attempt: "kickoff",
          state: finished ? "discussing" : "running",
          permission_mode: actions[0]?.permission_mode,
          history: [{ user: "Set up this Project.", assistant: reply }],
          draft: null,
          notice: null,
        }
      : null,
  });
  const app = await open("../App.tsx", {
    clock: {},
    width: 1120,
    height: 900,
    network: {
      [healthUrl]: healthy,
      [planUrl]: empty,
      [planUrl + "/permission-mode"]: { body: { permission_mode: "accept_edits" } },
      ["PUT " + planUrl + "/permission-mode"]: (request) => ({
        body: { permission_mode: JSON.parse(request.body!).permission_mode },
      }),
      [projectsUrl]: { body: { projects: [project] } },
      [projectUrl]: () => ({ body: status() }),
      [missionUrl]: {
        body: {
          mission_id: missionId,
          workflow: "onboarding",
          title: "Project Onboarding",
          project,
          phase: "onboarding",
        },
      },
      [missionUrl + "/onboarding"]: () => ({ body: status() }),
      ["POST " + projectUrl]: (request) => {
        actions.push(JSON.parse(request.body!));
        return { status: 202, body: { mission_id: missionId } };
      },
    },
  });
  const action = "id:captain-composer-dock >> role:button[Open onboarding]";
  await app.waitFor(action);
  await app.press("label:Permissions");
  await app.waitFor("label:Full access");
  await app.press("label:Full access");
  await app.waitUntil(() => !app.shows("Applying Full access…"));
  await app.press(action);
  await app.waitFor("Mission · Onboarding");
  expect(app.shows("Run onboarding")).toBe(false);
  await app.waitFor("Onboarding started");
  await app.waitFor(reply);
  reply += "\n\nI also found the test runner.";
  await app.wait(510);
  await app.waitFor("I also found the test runner.");
  expect(app.shows("Which scripts should I configure?")).toBe(false);
  finished = true;
  reply += "\n\nWhich scripts should I configure?";
  await app.wait(510);
  await app.waitFor("Which scripts should I configure?");
  await app.press("label:Captain");
  await app.waitFor(action);
  await app.press(action);
  await app.waitFor("Onboarding started");
  expect(actions).toEqual([
    {
      action: "start",
      token: "clean-snapshot",
      commit_existing: false,
      permission_mode: "full_access",
    },
  ]);
});

test("Project onboarding asks what to do with existing changes and confirms the proposal and opens the reviewed file diff", async () => {
  const project = { project_id: id, name: "API", root_path: "/repo/api" };
  const url = `${projectsUrl}/${project.project_id}/onboarding`;
  const missionId = "bc7afa0f-ba0a-47d0-99ce-ad902caec0de";
  const missionUrl = "http://127.0.0.1:47735/v1/missions/" + missionId;
  let prepared = false;
  const preflight = {
    session: null,
    changes: { token: "snapshot", entries: ["M  existing.txt"], can_commit: true },
    has_agents: false,
    has_config: true,
  };
  const review = {
    attempt: "review",
    history: [{ user: "Inspect the Project", assistant: "Review the root instructions." }],
    branch: "main",
    proposal: {
      id: "proposed",
      summary: "Add instructions for contributing.",
      confirmed: false,
      paths: ["AGENTS.md"],
    },
    changes: {
      integrated: { entries: [], incomplete: false },
      staged: { entries: [], incomplete: false },
      unstaged: { entries: [], incomplete: false },
      untracked: {
        entries: [
          {
            path: "AGENTS.md",
            path_hex: "4147454e54532e6d64",
            kind: "added",
            content: {
              kind: "text",
              truncated: false,
              patch:
                "diff --git a/AGENTS.md b/AGENTS.md\nnew file mode 100644\n--- /dev/null\n+++ b/AGENTS.md\n@@ -0,0 +1 @@\n+# Instructions\n",
            },
          },
        ],
        incomplete: false,
      },
    },
    notice: null,
    workflow_summary: "- Build: tdd",
  };
  const answers = "Q1 none, Q2 none, Q3 yes, Q4 none";
  const submitted: unknown[] = [];
  const completionConflict = 'The checked-out branch changed the reviewed paths "AGENTS.md".';
  let rejectCompletion = true;
  const app = await open("../App.tsx", {
    width: 1120,
    height: 900,
    network: {
      [healthUrl]: healthy,
      [planUrl]: empty,
      [projectsUrl]: { body: { projects: [project] } },
      [url]: () => ({
        body: {
          ...preflight,
          mission_id: prepared ? missionId : null,
          session: submitted.length === 4 ? { ...review, state: "done" } : null,
        },
      }),
      [boardUrl]: () => ({
        body: {
          cards: prepared
            ? [
                {
                  mission_id: missionId,
                  title: "Project Onboarding",
                  projects: [project],
                  phase: submitted.length === 4 ? "done" : "onboarding",
                  column: submitted.length === 4 ? "done" : "in_progress",
                  needs_attention: false,
                },
              ]
            : [],
          next_cursor: null,
        },
      }),
      [missionUrl]: () => ({
        body: {
          mission_id: missionId,
          workflow: "onboarding",
          title: "Project Onboarding",
          project,
          phase: submitted.length === 4 ? "done" : "onboarding",
        },
      }),
      [missionUrl + "/onboarding"]: () => ({
        body:
          submitted.length === 0
            ? preflight
            : {
                session: {
                  ...review,
                  state: ["discussing", "discussing", "ready", "done"][submitted.length - 1],
                  proposal:
                    submitted.length === 1
                      ? undefined
                      : { ...review.proposal, confirmed: submitted.length >= 3 },
                  history: [
                    {
                      user: "Set up this Project.",
                      assistant: "❓ **Q3** - **Build**\n\n➡️ **Recommended:** `tdd`.",
                    },
                    ...(submitted.length >= 2
                      ? [{ user: answers, assistant: "Review the root instructions." }]
                      : []),
                  ],
                },
              },
      }),
      ["POST " + url]: (request) => {
        expect(JSON.parse(request.body!)).toEqual({
          action: "prepare",
          permission_mode: "accept_edits",
        });
        prepared = true;
        return { status: 200, body: { mission_id: missionId } };
      },
      ["POST " + missionUrl + "/onboarding"]: (request) => {
        const action = JSON.parse(request.body!);
        if (action.action === "complete" && rejectCompletion) {
          rejectCompletion = false;
          return { status: 409, body: { message: completionConflict } };
        }
        submitted.push(action);
        return { status: submitted.length < 4 ? 202 : 200, body: { mission_id: missionId } };
      },
    },
  });
  const runOnboarding = "id:captain-composer-dock >> role:button[Run onboarding]";
  await app.waitFor(runOnboarding);
  expect(app.texts()).toContain(onboardingDescription);
  expect(app.shows("Set up Project")).toBe(false);
  expect(submitted).toEqual([]);
  await app.press(runOnboarding);
  await app.waitFor("Mission · Onboarding");
  await app.waitFor("label:Project Onboarding");
  await app.waitFor("Commit existing changes first");
  expect(app.shows("M  existing.txt")).toBe(true);
  await app.press("label:Captain");
  expect(submitted).toEqual([]);
  await app.press("label:Project Onboarding");
  await app.waitFor("Keep changes as-is");
  await app.press("Keep changes as-is");
  await app.waitFor("Message Onboarding agent");
  await app.waitFor("Onboarding started");
  expect(app.shows("Set up this Project.")).toBe(false);
  await app.type("label:Message Onboarding agent", answers);
  await app.press("Send");
  await app.waitFor("Confirm setup");
  expect(app.shows("Onboarding Ready")).toBe(false);
  await app.press("Confirm setup");
  await app.waitFor("Onboarding Ready");
  await app.press("label:View diff for AGENTS.md");
  await app.waitFor("# Instructions");
  await app.press("label:Chat");
  await app.waitFor(answers);
  await app.press("Complete");
  await app.waitFor(completionConflict);
  expect(app.texts().filter((text) => text === completionConflict)).toHaveLength(1);
  expect(app.shows("Onboarding Ready")).toBe(true);
  await app.press("Complete");
  await app.waitFor("Project setup complete");
  await app.waitFor("Mission · Done");
  expect(app.shows("Onboarding started")).toBe(true);
  await app.press("label:Captain");
  await app.waitFor("label:Message Captain");
  expect(app.shows(runOnboarding)).toBe(false);
  expect(submitted).toEqual([
    { action: "start", token: "snapshot", commit_existing: false },
    { action: "message", text: answers },
    { action: "confirm", proposal_id: "proposed" },
    { action: "complete", attempt: "review" },
  ]);
});

test("checks Host on open and retries after a connection failure", async () => {
  let hostOnline = false;
  const recoveryUrl = new URL("/v1/workspace/recovery", healthUrl).href;
  const app = await open("../App.tsx", {
    network: {
      [projectsUrl]: emptyRegistry,
      [healthUrl]: () => (hostOnline ? healthy : { error: "Connection refused" }),
      [planUrl]: empty,
      [recoveryUrl]: { body: { items: [] } },
    },
  });
  await app.waitFor("Host unavailable");

  hostOnline = true;
  await app.press("Check again");
  await app.waitFor("Local Host");

  const startup = app
    .requests()
    .filter(({ url }) => url !== boardUrl)
    .map(({ method, url }) => [method, url]);
  expect(startup.slice(0, 2)).toEqual([
    ["GET", healthUrl],
    ["GET", healthUrl],
  ]);
  expect(startup.slice(2).sort((a, b) => a[1].localeCompare(b[1]))).toEqual([
    ["GET", planUrl],
    ["GET", planUrl + "/permission-mode"],
    ["GET", projectsUrl],
    ["GET", recoveryUrl],
  ]);
});

test("re-enables retry when the Host does not finish responding", async () => {
  const app = await open("../App.tsx", {
    network: { [healthUrl]: { ...healthy, open: true } },
    clock: {},
  });
  expect(app.texts()).toContain("Checking connection…");
  expect(app.enabled("Check again")).toBe(false);
  await app.wait(5_100);
  await app.waitFor("Host unavailable");
  expect(app.enabled("Check again")).toBe(true);
});

for (const [name, response, label] of [
  [
    "incompatible version",
    { body: { protocol_version: 2, status: "ok" } },
    "Incompatible Host version",
  ],
  ["unknown status", { body: { protocol_version: 1, status: "unknown" } }, "Invalid Host response"],
  ["invalid JSON", { body: "<html>" }, "Invalid Host response"],
  ["HTTP error", { status: 503 }, "Host unavailable"],
] as const) {
  test(`reports ${name}`, async () => {
    const app = await open("../App.tsx", { network: { [healthUrl]: response } });
    await app.waitFor(label);
  });
}

function runningTurn(request_id = id, user_text = "Remember Cedar", assistant_text = "") {
  return { request_id, user_text, assistant_text, status: "running", error_code: null };
}

test("opens empty Plan and renders incremental reply after keyboard send", async () => {
  let accepted: ReturnType<typeof runningTurn> | undefined;
  let reads = 0;
  const app = await open("../App.tsx", {
    clock: {},
    network: {
      [projectsUrl]: emptyRegistry,
      [healthUrl]: healthy,
      [planUrl]: () => {
        if (!accepted) return empty;
        if (++reads === 1) return { body: { turns: [{ ...accepted, assistant_text: "Stored" }] } };
        return {
          body: { turns: [{ ...accepted, status: "completed", assistant_text: "Stored Cedar." }] },
        };
      },
      [`POST ${turnsUrl}`]: (request) => {
        const sent = JSON.parse(request.body!);
        accepted = runningTurn(sent.request_id, sent.text);
        return { status: 202, body: accepted };
      },
    },
  });
  await app.waitFor("Start a conversation with Captain.");
  expect(app.shows("id:project-tab-strip >> text:Add Project")).toBe(true);
  expect(app.shows("Choose Projects")).toBe(false);
  expect(app.shows("id:workspace-header >> label:Add Project")).toBe(true);
  expect(app.shows("label:Projects")).toBe(true);
  expect(app.enabled("id:composer-send")).toBe(false);
  await app.type(input, "Remember Cedar");
  expect(app.enabled("id:composer-send")).toBe(true);
  await app.submit(input);
  await app.waitFor("Waiting for Plan…");
  expect(app.enabled("label:Stop Captain")).toBe(true);
  await app.wait(510);
  await app.waitFor("Stored");
  await app.wait(510);
  await app.waitFor("Stored Cedar.");
  expect(app.requests().filter(({ method }) => method === "POST").length).toBe(1);
  expect(accepted?.user_text).toBe("Remember Cedar");
});

test("a fresh launch reads an existing turn and never submits it again", async () => {
  const initial = runningTurn(id, "Remember Cedar", "Stored");
  let turn = initial;
  const options = {
    clock: {},
    network: {
      [projectsUrl]: emptyRegistry,
      [healthUrl]: healthy,
      [planUrl]: () => ({ body: { turns: [turn] } }),
    },
  };
  const active = await open("../App.tsx", options);
  await active.waitFor("Stored");
  await active.waitFor("Waiting for Plan…");
  active.dispose();

  turn = { ...initial, status: "completed", assistant_text: "Stored Cedar." };
  const reopened = await open("../App.tsx", options);
  await reopened.waitFor("Stored Cedar.");
  expect(reopened.texts().filter((text) => text === "Remember Cedar").length).toBe(1);
  const requests = reopened.requests();
  expect(requests.filter(({ url }) => url === planUrl)).toHaveLength(1);
  expect(requests.some(({ url }) => url.includes("/v1/conversation-context/"))).toBe(false);
  expect(reopened.requests().every(({ method }) => method === "GET")).toBe(true);
});

test("refreshes and reuses the same ID and model when retrying an unconfirmed send", async () => {
  const attempts: { request_id: string; text: string }[] = [];
  const agentSelection = {
    profile_id: null,
    configuration: { agent_id: "pi", model: "example/model", options: { thought_level: "high" } },
  };
  let accepted:
    | (ReturnType<typeof runningTurn> & { agent_selection: typeof agentSelection })
    | undefined;
  const app = await open("../App.tsx", {
    clock: {},
    width: 1120,
    height: 760,
    network: {
      [projectsUrl]: emptyRegistry,
      [healthUrl]: healthy,
      ["http://127.0.0.1:47735/v1/agents"]: {
        body: {
          agents: [
            {
              agent_id: "pi",
              name: "Pi",
              availability: "available",
              models: [{ model_id: "example/model", name: "Example" }],
              options: [{ option_id: "thought_level", name: "Thinking", values: ["high"] }],
            },
          ],
        },
      },
      [planUrl]: () => (accepted ? { body: { turns: [accepted] } } : empty),
      [`POST ${turnsUrl}`]: (request) => {
        const sent = JSON.parse(request.body!);
        attempts.push(sent);
        if (attempts.length === 1) return { error: "Response lost" };
        accepted = { ...runningTurn(sent.request_id, sent.text), agent_selection: agentSelection };
        return { status: 202, body: accepted };
      },
    },
  });
  await app.waitFor("Start a conversation with Captain.");
  await app.press("label:Model and runtime: Choose model");
  await app.press("role:option[Example]");
  await app.press("role:radio[High]");
  await app.keyboard.press("escape");
  await app.type(input, "Remember Cedar");
  await app.press("id:composer-send");
  await app.waitFor("Couldn’t confirm delivery. Check the transcript before sending again.");
  await app.wait(510);
  await app.waitFor("Local Host");
  expect(app.enabled("id:composer-send")).toBe(true);
  await app.press("id:composer-send");
  await app.waitFor("Waiting for Plan…");
  expect(attempts.length).toBe(2);
  expect(attempts[0]).toEqual({
    request_id: attempts[0].request_id,
    text: "Remember Cedar",
    agent_selection: agentSelection,
  });
  expect(attempts[1]).toEqual(attempts[0]);
  const flows = app.requests().filter(({ url }) => url === planUrl || url === turnsUrl);
  expect(flows.slice(-2).map(({ method }) => method)).toEqual(["GET", "POST"]);
});

test("recognizes an accepted turn after a lost response without posting again", async () => {
  let accepted: ReturnType<typeof runningTurn> | undefined;
  const app = await open("../App.tsx", {
    clock: {},
    network: {
      [projectsUrl]: emptyRegistry,
      [healthUrl]: healthy,
      [planUrl]: () => (accepted ? { body: { turns: [accepted] } } : empty),
      [`POST ${turnsUrl}`]: (request) => {
        const sent = JSON.parse(request.body!);
        accepted = runningTurn(sent.request_id, sent.text);
        return { error: "Response lost" };
      },
    },
  });
  await app.waitFor("Start a conversation with Captain.");
  await app.type(input, "Remember Cedar");
  await app.press("id:composer-send");
  await app.waitFor("Reconnecting to Host…");
  await app.wait(510);
  await app.waitFor("Waiting for Plan…");
  await app.waitFor("Remember Cedar");
  expect(app.requests().filter(({ method }) => method === "POST").length).toBe(1);
});

test("renders partial Markdown during a polling failure and recovers", async () => {
  let offline = false;
  let turn = runningTurn(id, "Remember Cedar", "## Stored");
  const app = await open("../App.tsx", {
    clock: {},
    network: {
      [projectsUrl]: emptyRegistry,
      [healthUrl]: healthy,
      [planUrl]: () => (offline ? { error: "Connection lost" } : { body: { turns: [turn] } }),
    },
  });
  await app.waitFor("Stored");
  offline = true;
  await app.wait(510);
  await app.waitFor("Reconnecting to Host…");
  expect(app.texts()).toContain("Stored");
  expect(app.enabled("id:composer-send")).toBe(false);
  offline = false;
  turn = { ...turn, status: "completed", assistant_text: "## Stored\n\nStored Cedar." };
  await app.wait(510);
  await app.waitFor("Stored Cedar.");
  await app.waitFor("Local Host");
});

test("does not use a malformed Plan snapshot", async () => {
  const app = await open("../App.tsx", {
    clock: {},
    network: {
      [projectsUrl]: emptyRegistry,
      [healthUrl]: healthy,
      [planUrl]: { body: { turns: [{ ...runningTurn(), error_code: "host_interrupted" }] } },
    },
  });
  await app.waitFor("Reconnecting to Host…");
  expect(app.enabled("id:composer-send")).toBe(false);
});

const api = {
  project_id: "11111111-1111-4111-8111-111111111111",
  name: "API",
  root_path: "/src/api",
};
const desktop = {
  project_id: "22222222-2222-4222-8222-222222222222",
  name: "Desktop",
  root_path: "/src/desktop",
};
const alpha = "a".repeat(40);
const beta = "b".repeat(64);

test("only a confirmed picker choice registers; cancel, invalid, retry and alias remain distinct", async () => {
  let choice = { status: "cancelled", path: "" };
  let resolvePicker: (() => void) | undefined;
  let pickerOpened: (() => void) | undefined;
  let hold = false;
  const registrations: string[] = [];
  const app = await open("../App.tsx", {
    clock: {},
    modules: {
      "sakti-folder-picker": {
        "FolderPicker.choose": async () => {
          if (hold)
            await new Promise<void>((resolve) => {
              resolvePicker = resolve;
              pickerOpened?.();
            });
          return choice;
        },
      },
    },
    network: {
      [healthUrl]: healthy,
      [planUrl]: empty,
      [projectsUrl]: emptyRegistry,
      [`POST ${projectsUrl}`]: (request) => {
        const { path } = JSON.parse(request.body!);
        registrations.push(path);
        return path === "/invalid"
          ? { status: 422, body: { code: "invalid_checkout" } }
          : { status: path === "/alias" ? 200 : 201, body: api };
      },
    },
  });
  await app.press("label:Add Project");
  await app.waitFor("id:add-project-page");
  expect(app.shows("label:Files")).toBe(false);
  const before = app.requests().filter(({ url }) => url === projectsUrl).length;
  const addProject = "Open Local Folder";
  await app.press(addProject);
  expect(app.requests().filter(({ url }) => url === projectsUrl).length).toBe(before);
  choice = { status: "selected", path: "/invalid" };
  await app.press(addProject);
  await app.waitFor("Not a readable Git checkout with a commit. Choose another folder.");
  choice = { status: "selected", path: "/src/api" };
  hold = true;
  const opened = new Promise<void>((resolve) => {
    pickerOpened = resolve;
  });
  const pressed = app.press(addProject);
  try {
    // NSH waits for the async press handler to settle. Observe the pending
    // chooser before awaiting the completed press.
    await Promise.race([opened, pressed]);
    expect(app.enabled(addProject)).toBe(false);
    expect(registrations).toEqual(["/invalid"]);
  } finally {
    hold = false;
    resolvePicker?.();
    await pressed;
  }
  await app.waitFor("role:tab[API]");
  await app.waitUntil(() => !app.shows("id:add-project-page"));
  await app.press("label:Add Project");
  await app.waitFor("Recent Projects");
  choice = { status: "selected", path: "/alias" };
  await app.press(addProject);
  await app.waitUntil(() => !app.shows("id:add-project-page"));
  expect(registrations).toEqual(["/invalid", "/src/api", "/alias"]);
  await app.press("label:Projects");
  await app.waitFor("No Projects selected");
  await app.press("Choose Projects");
  expect(app.shows("id:project-actions >> text:API")).toBe(true);
});

test("cloning keeps failed input and opens the registered Project from the welcome page", async () => {
  const clones: unknown[] = [];
  const app = await open("../App.tsx", {
    width: 1120,
    height: 800,
    network: {
      [healthUrl]: healthy,
      [planUrl]: empty,
      [projectsUrl]: { body: { projects: [desktop] } },
      [`${projectsUrl}/${desktop.project_id}/onboarding`]: {
        body: { session: null, has_agents: true, has_config: true },
      },
      [`${projectsUrl}/${api.project_id}/onboarding`]: {
        body: { session: null, has_agents: true, has_config: false },
      },
      [`POST ${projectsUrl}/clone`]: (request) => {
        clones.push(JSON.parse(request.body!));
        return clones.length === 1
          ? { status: 502, body: { code: "clone_failed" } }
          : { status: 201, body: api };
      },
    },
  });
  await app.waitFor("label:Message Captain");
  expect(app.shows("Project onboarding")).toBe(false);
  await app.type(input, "Keep this draft");
  await app.press("label:Add Project");
  await app.press("Clone Git Repository");
  const url = "https://github.com/example/api.git";
  await app.type("label:Repository URL", url);
  await app.type("label:Save to", "/src");
  await app.press("Clone Repository");
  await app.waitFor("Couldn’t clone the repository. Check the URL and access, then try again.");
  expect(app.value("label:Repository URL")).toBe(url);
  expect(app.value("label:Save to")).toBe("/src");
  await app.press("Clone Repository");
  await app.waitFor("role:tab[API]");
  await app.waitUntil(() => !app.shows("id:add-project-page"));
  await app.waitFor("id:captain-composer-dock >> role:button[Run onboarding]");
  expect(app.texts()).toContain(onboardingDescription);
  await app.press("Dismiss");
  expect(app.shows("Project onboarding")).toBe(false);
  expect(app.value(input)).toBe("Keep this draft");
  expect(clones).toEqual([
    { url, destination: "/src" },
    { url, destination: "/src" },
  ]);
  await app.press("label:Add Project");
  await app.waitFor("label:Open API");
  await app.waitUntil(
    () => app.storage()["sakti.projects.recent"]?.includes(api.project_id) === true,
  );
  await app.press("label:Remove API from Recents");
  await app.waitUntil(() => app.storage()["sakti.projects.recent"] === "[]");
  expect(app.shows("label:Open API")).toBe(false);
  expect(app.shows("role:tab[API]")).toBe(true);
});

test("explicit scope is sorted on send and provenance stays in the global transcript when narrowing", async () => {
  const prior = {
    ...runningTurn(id, "Earlier question", "The earlier answer."),
    status: "completed",
    project_scope: [{ project_id: desktop.project_id, name: desktop.name, commit: beta }],
  };
  let sent: { request_id: string; text: string; project_ids: string[] } | undefined;
  const scope = [
    { project_id: api.project_id, name: api.name, commit: alpha },
    { project_id: desktop.project_id, name: desktop.name, commit: beta },
  ];
  const app = await open("../App.tsx", {
    clock: {},
    network: {
      [healthUrl]: healthy,
      [projectsUrl]: { body: { projects: [desktop, api] } },
      [planUrl]: () => ({
        body: {
          turns: sent
            ? [
                prior,
                {
                  ...runningTurn(sent.request_id, sent.text, "Two sources."),
                  status: "completed",
                  project_scope: scope,
                },
              ]
            : [prior],
        },
      }),
      [`POST ${turnsUrl}`]: (request) => {
        const input = JSON.parse(request.body!);
        sent = input;
        return {
          status: 202,
          body: {
            ...runningTurn(input.request_id, input.text),
            project_scope: scope.map((p) => ({ ...p, commit: null })),
          },
        };
      },
    },
  });
  await app.waitFor("The earlier answer.");
  await app.press("label:Projects");
  await app.press("Choose Projects");
  await app.press("label:Include Desktop, /src/desktop");
  await app.press("label:Include API, /src/api");
  await app.waitFor("Selected: Desktop, API");
  await app.press("Hide Projects");
  await app.keyboard.press("escape");
  await app.type(input, "What connects them?");
  await app.press("id:composer-send");
  await app.waitFor("Waiting for Plan…");
  expect(sent?.project_ids).toEqual([api.project_id, desktop.project_id]);
  await app.wait(510);
  await app.waitFor("Two sources.");
  await app.waitFor(`API · ${alpha}`);
  await app.waitFor(`Desktop · ${beta}`);
  await app.press("label:Projects");
  await app.press("Choose Projects");
  await app.press("label:Include Desktop, /src/desktop");
  await app.waitFor("Selected: API");
  await app.press("Hide Projects");
  await app.keyboard.press("escape");
  expect(app.texts()).toContain("The earlier answer.");
});

test("registered Project tabs stay in the upper-right header when switching workspace sections", async () => {
  const app = await open("../App.tsx", {
    platform: "linux",
    width: 1120,
    height: 760,
    network: {
      [healthUrl]: healthy,
      [planUrl]: empty,
      [projectsUrl]: { body: { projects: [api, desktop] } },
      [projectsUrl + "/" + desktop.project_id + "/files"]: {
        body: { paths: ["desktop.txt"], incomplete: false },
      },
    },
  });
  const strip = "id:project-tab-strip";
  const apiTab = strip + " >> role:tab[API]";
  const desktopTab = strip + " >> role:tab[Desktop]";
  await app.waitFor(apiTab);
  expect(app.accessibility(apiTab)?.selected).toBe(true);
  const header = app.layout("id:workspace-header")!;
  const tabs = app.layout(strip)!;
  expect(tabs.x).toBeGreaterThan(header.x + header.width / 2);
  expect(header.x + header.width - tabs.x - tabs.width).toBeLessThan(60);
  expect(tabs.width).toBeGreaterThan(110);
  const apiPath = "text:/^/src/api$/";
  const desktopPath = "text:/^/src/desktop$/";
  const tooltipSelector = "id:app-tooltip";
  await app.hover(apiTab);
  await app.waitFor(tooltipSelector + " >> " + apiPath);
  const tooltip = app.layout(tooltipSelector)!;
  const label = app.layout(tooltipSelector + " >> " + apiPath)!;
  expect(Math.abs(tooltip.width - label.width - 16)).toBeLessThan(1);
  expect(Math.abs(tooltip.height - label.height - 8)).toBeLessThan(1);
  await app.hover(desktopTab);
  await app.waitFor(tooltipSelector + " >> " + desktopPath);
  expect(app.shows(apiPath)).toBe(false);
  await app.press(desktopTab);
  expect(app.accessibility(desktopTab)?.selected).toBe(true);
  await app.press("label:Files");
  expect(app.accessibility(desktopTab)?.selected).toBe(true);
  await app.press("label:Add Project");
  await app.waitFor("id:add-project-page");
  expect(app.shows("label:Files")).toBe(false);
  await app.press(desktopTab);
  await app.waitFor("role:tree[Desktop files]");
  await app.waitFor("role:treeitem[desktop.txt]");
});

test("changing only the scope after an ambiguous send creates a new request ID", async () => {
  const attempts: { request_id: string; text: string; project_ids?: string[] }[] = [];
  const app = await open("../App.tsx", {
    clock: {},
    network: {
      [healthUrl]: healthy,
      [planUrl]: empty,
      [projectsUrl]: { body: { projects: [api] } },
      [`POST ${turnsUrl}`]: (request) => {
        const submission = JSON.parse(request.body!);
        attempts.push(submission);
        if (attempts.length === 1) return { error: "Response lost" };
        return {
          status: 202,
          body: { ...runningTurn(submission.request_id, submission.text), project_scope: [] },
        };
      },
    },
  });
  await app.press("label:Projects");
  await app.waitFor("No Projects selected");
  await app.press("Choose Projects");
  await app.press("label:Include API, /src/api");
  await app.keyboard.press("escape");
  await app.type(input, "Same question");
  await app.press("id:composer-send");
  await app.waitFor("Reconnecting to Host…");
  await app.wait(510);
  await app.waitFor("Local Host");
  await app.press("label:Projects");
  await app.press("Choose Projects");
  await app.press("label:Include API, /src/api");
  await app.waitFor("No Projects selected");
  await app.keyboard.press("escape");
  await app.press("id:composer-send");
  await app.waitFor("Waiting for Plan…");
  expect(attempts.length).toBe(2);
  expect(attempts[0].project_ids).toEqual([api.project_id]);
  expect(attempts[1].project_ids ?? []).toEqual([]);
  expect(attempts[0].request_id === attempts[1].request_id).toBe(false);
});

test("an unavailable Project names the affected checkout and keeps unresolved provenance", async () => {
  const app = await open("../App.tsx", {
    network: {
      [healthUrl]: healthy,
      [projectsUrl]: { body: { projects: [api, desktop] } },
      [planUrl]: {
        body: {
          turns: [
            {
              ...runningTurn(),
              status: "failed",
              error_code: "project_unavailable",
              error_project_id: desktop.project_id,
              project_scope: [
                { project_id: api.project_id, name: api.name, commit: alpha },
                { project_id: desktop.project_id, name: desktop.name, commit: null },
              ],
            },
          ],
        },
      },
    },
  });
  await app.waitFor(
    "Desktop is unavailable. Restore the checkout or change your selection and send again.",
  );
  expect(app.texts()).toContain("Desktop · Revision not resolved");
});

test("older Exploration records retain their reply and project scope without an extra action", async () => {
  const explorationUrl = `http://127.0.0.1:47735/v1/explorations/${linkedTurn.exploration_id}`;
  const app = await open("../App.tsx", {
    height: 1200,
    clock: {},
    network: {
      [healthUrl]: healthy,
      [projectsUrl]: { body: { projects: [api] } },
      [planUrl]: { body: { turns: [legacyTurn, linkedTurn] } },
    },
  });
  await app.waitFor(linkedTurn.assistant_text);
  expect(app.texts()).toContain("API · " + linkedTurn.project_scope[0].commit);
  expect(app.texts()).not.toContain("View exploration");
  expect(app.requests().some((r) => r.url === explorationUrl)).toBe(false);
});

test("explicit null references never become actions, even if the reply mentions exploration", async () => {
  const app = await open("../App.tsx", {
    network: {
      [healthUrl]: healthy,
      [projectsUrl]: emptyRegistry,
      [planUrl]: {
        body: { turns: [{ ...unlinkedTurn, assistant_text: "Open your exploration." }] },
      },
    },
  });
  await app.waitFor("Open your exploration.");
  expect(app.texts()).not.toContain("View exploration");
});
