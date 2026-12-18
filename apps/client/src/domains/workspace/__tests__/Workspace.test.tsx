import { expect, open, test } from "nsh/test";
import { changes } from "~/domains/repository/testing/sample-changes";
import { repositories } from "~/domains/repository/testing/sample-repositories";
import savedMission from "~/fixtures/protocol/mission/mission.json";

const origin = "http://127.0.0.1:47735";
const board = origin + "/v1/missions?view=board&limit=100";
const mission = {
  mission_id: "eb03fdb1-9449-4e94-8808-21b6725767ad",
  title: "Roll out single sign-on",
  column: "in_progress",
  projects: [{ name: "API" }, { name: "Desktop" }],
  needs_attention: false,
};

const checkoutProjects = [
  { project_id: "4f482f39-f045-4eee-aa46-f60c43b3dbc1", name: "API", root_path: "/repo/api" },
  {
    project_id: "4f482f39-f045-4eee-aa46-f60c43b3dbc2",
    name: "Desktop",
    root_path: "/repo/desktop",
  },
];
const projectRoutes = [
  "/v1/projects/" + checkoutProjects[0].project_id,
  "/v1/projects/" + checkoutProjects[1].project_id,
].map((path) => origin + path);
const checkoutNetwork = Object.fromEntries(
  (["api", "desktop"] as const).flatMap((key, index) => {
    const base = projectRoutes[index];
    const files = repositories[key].files;
    const section = (stage: "staged" | "unstaged") => ({
      incomplete: false,
      entries: changes[key]
        .filter((entry) => entry.stage === stage)
        .map((entry, index) => ({
          path: entry.path,
          path_hex: (index + 1).toString(16).padStart(2, "0"),
          kind: entry.status === "A" ? "added" : "modified",
          content: { kind: "text", patch: entry.patch, truncated: false },
        })),
    });
    return [
      [base + "/files", { body: { paths: files.map(({ path }) => path), incomplete: false } }],
      [
        base + "/git",
        {
          body: {
            staged: section("staged"),
            unstaged: section("unstaged"),
            integrated: { entries: [], incomplete: false },
            untracked: { entries: [], incomplete: false },
          },
        },
      ],
      ...files.map((file) => [
        base + "/files?path=" + encodeURIComponent(file.path),
        { body: { source: file.source } },
      ]),
    ];
  }),
);

test("Workspace rails show empty states without requesting a checkout", async () => {
  const app = await open("../../../App.tsx", {
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: { body: { turns: [] } },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [board]: { body: { cards: [], next_cursor: null } },
    },
  });
  for (const [rail, message, sample] of [
    ["Files", "Open a Project to browse files.", "Sample files"],
    ["Git", "Open a Project to see changes.", "Sample changes"],
    ["Scripts", "Open a Project to see scripts.", "Sample scripts"],
  ]) {
    await app.press("label:" + rail);
    await app.waitFor(message);
    expect(app.shows(sample)).toBe(false);
  }
  expect(app.requests().filter(({ url }) => /\/v1\/projects\//.test(url))).toEqual([]);
});

test("Files uses native tree navigation and preserves open tabs and the Captain draft", async () => {
  const app = await open("../../../App.tsx", {
    width: 1120,
    height: 800,
    platform: "linux",
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: { body: { turns: [] } },
      [origin + "/v1/projects"]: { body: { projects: checkoutProjects } },
      ...checkoutNetwork,
      [board]: { body: { cards: [], next_cursor: null } },
    },
  });
  const callback = "role:treeitem[callback.ts]";
  const callbackTab = "role:tab[API / src/auth/callback.ts]";
  const desktopTab = "role:tab[Desktop / src/views/SignIn.tsx]";

  await app.type("id:plan-message", "Keep this draft");
  await app.press("label:Files");
  await app.waitFor("role:tree[API files]");
  expect(app.shows(callback)).toBe(false);
  await app.press("role:treeitem[src]");
  await app.press("role:treeitem[auth]");
  await app.press("text:callback.ts");
  await app.waitFor(callbackTab);
  await app.press("role:tree[API files] >> text:callback.ts");
  expect(app.count(callbackTab)).toBe(1);
  const sessionTab = "role:tab[API / src/auth/session.ts]";
  await app.keyboard.press("down");
  expect(app.accessibility("role:treeitem[session.ts]")?.selected).toBe(true);
  expect(app.shows(sessionTab)).toBe(false);
  await app.keyboard.press("enter");
  await app.waitFor(sessionTab);
  await app.press("label:Close API / src/auth/session.ts");

  await app.type("label:Search files", "no such file");
  await app.waitFor("No matching files.");
  await app.clear("label:Search files");
  await app.waitFor(callback);
  await app.press("role:tab[Desktop]");
  await app.waitFor("role:tree[Desktop files]");
  await app.type("label:Search files", "signin");
  await app.waitFor("role:treeitem[SignIn.tsx]");
  await app.press("text:SignIn.tsx");
  await app.waitFor(desktopTab);

  await app.press("label:Inbox");
  expect(app.value("id:plan-message")).toBe("Keep this draft");
  await app.press("label:Files");
  expect(app.value("label:Search files")).toBe("signin");
  await app.press("label:Close Desktop / src/views/SignIn.tsx");
  await app.press("role:tab[API]");
  await app.press(callbackTab);
  await app.waitFor("text:API / src/auth/callback.ts");
  await app.press("label:Close API / src/auth/callback.ts");
  await app.waitFor("Open a file from the sidebar.");
});

test("Git opens read-only diffs by click and shares tabs with Files", async () => {
  const app = await open("../../../App.tsx", {
    width: 1120,
    height: 800,
    platform: "linux",
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: { body: { turns: [] } },
      [origin + "/v1/projects"]: { body: { projects: checkoutProjects } },
      ...checkoutNetwork,
      [board]: { body: { cards: [], next_cursor: null } },
    },
  });
  const staged = "label:Staged Changes: src/auth/session.ts";
  const callback = "label:Changes: src/auth/callback.ts";
  const diffTab = "role:tab[Diff: API / src/auth/callback.ts]";
  const sourceTab = "role:tab[API / src/auth/callback.ts]";

  await app.press("label:Git");
  await app.waitFor(staged);
  await app.press("role:button[Staged Changes]");
  expect(app.shows(staged)).toBe(false);
  expect(app.shows(callback)).toBe(true);
  await app.type("label:Search changes", "no such file");
  await app.waitFor("No matching changes.");
  await app.clear("label:Search changes");
  expect(app.shows(staged)).toBe(false);
  await app.press("role:button[Staged Changes]");
  await app.waitFor(staged);
  await app.press(staged);
  await app.waitFor("role:tab[Staged diff: API / src/auth/session.ts]");
  await app.press(callback);
  await app.waitFor(diffTab);
  await app.waitFor("text:-1,1 +1,6");
  await app.press(callback);
  expect(app.count(diffTab)).toBe(1);

  await app.type("label:Search changes", "callback");
  expect(app.shows(staged)).toBe(false);
  await app.press("label:View all changes");
  await app.waitFor("role:tab[API / All changes]");
  await app.waitFor("text:tests/sso.test.ts");
  await app.press("role:button[tests/sso.test.ts]");
  expect(app.accessibility("role:button[tests/sso.test.ts]")?.expanded).toBe(false);
  await app.press("role:button[tests/sso.test.ts]");
  await app.waitFor("text:-0,0 +1,1");
  await app.press("label:Files");
  await app.waitFor("role:tree[API files]");
  await app.press("role:treeitem[src]");
  await app.press("role:treeitem[auth]");
  await app.press("text:callback.ts");
  await app.waitFor(sourceTab);
  expect(app.shows(diffTab)).toBe(true);
  await app.press("label:Git");
  expect(app.value("label:Search changes")).toBe("callback");
  await app.press("role:tab[Desktop]");
  expect(app.value("label:Search changes")).toBe("");
  await app.press("label:Changes: src/views/SignIn.tsx");
  await app.waitFor("role:tab[Diff: Desktop / src/views/SignIn.tsx]");
  expect(app.requests().every((request) => request.method === "GET")).toBe(true);
});

test("Chat shows saved context in chronological order and preserves the Captain draft", async () => {
  const missionUrl = origin + "/v1/missions/" + savedMission.mission_id;
  const app = await open("../../../App.tsx", {
    width: 1120,
    height: 850,
    platform: "linux",
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: {
        body: {
          turns: [
            {
              request_id: "4f482f39-f045-4eee-aa46-f60c43b3d001",
              status: "completed",
              user_text: "Compare sign-in approaches.",
              assistant_text: "Approaches compared.",
              error_code: null,
            },
            {
              request_id: "4f482f39-f045-4eee-aa46-f60c43b3d002",
              status: "completed",
              user_text: "Keep email sign-in.",
              assistant_text: "Email stays available.",
              error_code: null,
              activity: {
                started_ms: 1000,
                ended_ms: 2000,
                truncated: false,
                calls: [
                  {
                    ordinal: 1,
                    kind: "other",
                    name: "list_projects",
                    path: null,
                    status: "completed",
                  },
                ],
              },
            },
          ],
        },
      },
      [origin + "/v1/conversation-context/4f482f39-f045-4eee-aa46-f60c43b3d002"]: {
        status: 404,
        body: { code: "unknown_operation" },
      },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [board]: {
        body: { cards: [{ ...mission, mission_id: savedMission.mission_id }], next_cursor: null },
      },
      [missionUrl]: { body: savedMission },
      [missionUrl + "/lifecycle"]: { status: 404, body: { code: "build_not_found" } },
    },
  });
  await app.type("id:plan-message", "Keep this draft");
  expect(app.shows("label:Context")).toBe(false);
  await app.press("label:Context usage");
  await app.waitFor("Runtime hasn’t reported context usage.");
  expect(app.shows("role:progressbar[Context window used]")).toBe(false);
  await app.press("View details");
  await app.waitFor("Captain context");
  expect(app.shows("id:plan-message")).toBe(false);
  expect(app.shows("label:Turn")).toBe(false);
  for (const label of ["User", "Captain"]) {
    for (const index of [0, 1]) {
      await app.press(`label:Prompt breakdown >> label:${label} >> nth=${index}`);
    }
  }
  const messages = [
    "Compare sign-in approaches.",
    "Approaches compared.",
    "Keep email sign-in.",
    "Email stays available.",
  ];
  expect(
    app.texts().flatMap((text) => messages.filter((message) => text.includes(message))),
  ).toEqual(messages);
  await app.press("label:Runtime input and tools >> nth=1");
  await app.waitFor("No runtime capture for this turn.");
  await app.press("label:list_projects");
  expect(app.texts().some((text) => text.includes('"name": "list_projects"'))).toBe(true);
  await app.press("Back to chat");
  expect(app.value("id:plan-message")).toBe("Keep this draft");

  await app.press("label:" + mission.title);
  await app.waitFor("Mission · Specify");
  await app.press("label:Context usage");
  await app.press("View details");
  await app.waitFor("Leader context");
  expect(app.shows("Mission · Specify")).toBe(true);
  expect(app.shows("Captain context")).toBe(false);
  await app.press("Back to chat");
  await app.waitFor("id:mission-transcript");
  expect(app.requests().every((request) => request.method === "GET")).toBe(true);
});

test("Scripts uses the selected Project and runs only on explicit action", async () => {
  const project = checkoutProjects[0];
  const url = projectRoutes[0] + "/scripts";
  const script = { id: project.project_id + ":dev", name: "dev", command: "bun run dev" };
  let ran = false;
  const app = await open("../../../App.tsx", {
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: { body: { turns: [] } },
      [origin + "/v1/projects"]: { body: { projects: checkoutProjects } },
      [board]: { body: { cards: [], next_cursor: null } },
      [url]: () => ({
        body: {
          projects: [
            {
              id: project.project_id,
              name: project.name,
              directory: project.root_path,
              notice: null,
              scripts: [script],
              splits: [],
            },
          ],
          runs: ran
            ? [
                {
                  run_id: "run",
                  script_id: script.id,
                  name: script.name,
                  command: script.command,
                  state: "finished",
                  exit_code: 0,
                  output: "Project script ran",
                },
              ]
            : [],
        },
      }),
      ["POST " + url]: (request) => {
        expect(JSON.parse(request.body!)).toEqual({ action: "run", script_id: script.id });
        ran = true;
        return { body: {} };
      },
      [projectRoutes[1] + "/scripts"]: {
        body: {
          projects: [
            {
              id: checkoutProjects[1].project_id,
              name: "Desktop",
              directory: "/repo/desktop",
              notice: "No package scripts in this Project.",
              scripts: [],
              splits: [],
            },
          ],
          runs: [],
        },
      },
    },
  });
  await app.press("label:Scripts");
  await app.waitFor("label:Run dev");
  expect(ran).toBe(false);
  await app.press("label:Run dev");
  await app.waitFor("label:Rerun dev");
  expect(ran).toBe(true);
  await app.press("role:tab[Desktop]");
  await app.waitFor("No package scripts in this Project.");
  expect(app.shows("label:Open script dev")).toBe(false);
});

test("Captain floats the composer over a full-height transcript and can jump to latest", async () => {
  const turns = Array.from({ length: 120 }, (_, index) => ({
    request_id: `6a1c206b-2e9e-45fa-9a0d-${String(index).padStart(12, "0")}`,
    status: "interrupted",
    user_text: `Question ${index + 1}`,
    assistant_text: `Reply ${index + 1}`,
    error_code: "host_interrupted",
  }));
  const app = await open("../../../App.tsx", {
    width: 1120,
    height: 760,
    platform: "linux",
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: { body: { turns } },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [board]: { body: { cards: [], next_cursor: null } },
    },
  });
  const transcript = "id:captain-transcript";
  const composer = "id:captain-composer-dock";
  await app.waitFor("Reply 120");
  const list = app.layout(transcript)!;
  const dock = app.layout(composer)!;
  expect(Math.abs(list.y + list.height - dock.y - dock.height)).toBeLessThan(2);
  const reply = app.layout("Reply 120")!;
  expect(reply.y + reply.height).toBeLessThan(dock.y);
  await app.scroll(transcript, -300);
  await app.waitUntil(() => (app.layout("Reply 120")?.y ?? Infinity) > reply.y);
  expect(app.layout(composer)).toEqual(dock);
  expect(app.layout(transcript)).toEqual(list);
  await app.type("id:plan-message", "A draft");
  expect(app.value("id:plan-message")).toBe("A draft");
  await app.press("label:Context usage");
  await app.press("View details");
  await app.waitFor("Captain context");
  await app.press("Back to chat");
  await app.waitUntil(() => (app.layout("Reply 120")?.y ?? Infinity) > reply.y);
  expect(app.value("id:plan-message")).toBe("A draft");
  await app.press("Jump to latest");
  await app.waitUntil(() => {
    const latest = app.layout("Reply 120");
    return !!latest && latest.y + latest.height < dock.y;
  });
  expect(app.value("id:plan-message")).toBe("A draft");
});

test("Terminal runs a local shell and keeps its session and height when hidden", async () => {
  const app = await open("../../../App.tsx", {
    width: 1120,
    height: 800,
    platform: "linux",
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: { body: { turns: [] } },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [board]: { body: { cards: [], next_cursor: null } },
    },
  });
  const panel = "id:terminal-panel";
  const height = () => app.layout(panel)?.height ?? 0;
  await app.type("id:plan-message", "Keep this draft");
  expect(app.shows(panel)).toBe(false);
  await app.keyboard.press("ctrl+`");
  await app.waitFor("Local shell");
  for (const key of "tty") await app.keyboard.press(key);
  await app.keyboard.press("enter");
  const ptyPaths = () => app.texts().filter((text) => /^\/dev\/pts\/\d+$/.test(text.trim()));
  await app.waitUntil(() => ptyPaths().length === 1);
  const initialHeight = height();
  expect(initialHeight).toBeGreaterThan(0);
  await app.drag("label:Resize terminal panel", { x: 0, y: -54 });
  expect(height()).toBeGreaterThan(initialHeight);
  const resizedHeight = height();
  await app.keyboard.press("alt+shift+up");
  expect(height()).toBeGreaterThan(resizedHeight);
  const savedHeight = height();
  await app.keyboard.press("ctrl+`");
  await app.waitFor(panel, { state: "gone" });
  expect(app.value("id:plan-message")).toBe("Keep this draft");
  await app.keyboard.press("enter");
  await app.waitFor(panel);
  expect(height()).toBe(savedHeight);
  expect(ptyPaths()).toHaveLength(1);
  for (const key of "exit") await app.keyboard.press(key);
  await app.keyboard.press("enter");
  await app.waitFor("Shell exited");
  expect(app.shows("New shell")).toBe(true);
  await app.press("label:Hide terminal panel");
  await app.waitFor(panel, { state: "gone" });
  expect(app.requests().every((request) => request.method === "GET")).toBe(true);
});

test("Terminal font loads the saved override and can return to automatic selection", async () => {
  const key = "sakti.terminal.font";
  const app = await open("../../../App.tsx", {
    width: 1120,
    height: 800,
    platform: "linux",
    reducedMotion: true,
    storage: { [key]: "DejaVu Sans Mono" },
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: { body: { turns: [] } },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [board]: { body: { cards: [], next_cursor: null } },
    },
  });
  const field = "label:Terminal font family";
  await app.press("label:Settings");
  await app.keyboard.press("ctrl+f");
  await app.type("label:Search settings", "font");
  expect(app.shows("label:Providers settings")).toBe(false);
  await app.press("label:Terminal settings");
  await app.waitUntil(() => app.value(field) === "DejaVu Sans Mono");
  await app.type(field, "x");
  await app.keyboard.press("ctrl+a");
  await app.keyboard.press("backspace");
  await app.press("Save font");
  await app.waitUntil(() => app.storage()[key] === "");
  await app.press("Back to workspace");
  await app.press("label:Settings");
  await app.press("label:Terminal settings");
  expect(app.value(field)).toBe("");
  await app.type(field, "CaskaydiaCove Nerd Font Mono");
  await app.press("Save font");
  await app.waitUntil(() => app.storage()[key] === "CaskaydiaCove Nerd Font Mono");
});

test("replaces the Mission hover preview when moving between rows", async () => {
  const nextMission = {
    ...mission,
    mission_id: "7203051f-a022-4cbe-8b89-e22ea5e40d25",
    title: "Offline sync",
    projects: [{ name: "Client" }],
  };
  const app = await open("../../../App.tsx", {
    platform: "linux",
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: { body: { turns: [] } },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [board]: { body: { cards: [mission, nextMission], next_cursor: null } },
    },
  });

  await app.waitFor(mission.title);
  await app.hover("label:" + mission.title);
  await app.waitFor("id:mission-preview");
  expect(app.shows("id:mission-preview >> text:API · Desktop")).toBe(true);
  await app.hover("label:" + nextMission.title);
  await app.waitFor("id:mission-preview >> text:Client");
  expect(app.count("id:mission-preview")).toBe(1);
  await app.hover("label:" + mission.title);
  await app.waitFor("id:mission-preview >> text:API · Desktop");
  expect(app.shows("id:mission-preview >> text:Client")).toBe(false);
  await app.keyboard.press("escape");
  await app.waitFor("id:mission-preview", { state: "gone" });
});

test("retains the Mission board and Captain draft through a Host outage", async () => {
  let state: "initial" | "offline" | "recovered" = "initial";
  const app = await open("../../../App.tsx", {
    clock: {},
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: { body: { turns: [] } },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [board]: () =>
        state === "offline"
          ? { error: "Connection lost" }
          : {
              body: {
                cards: [
                  state === "initial"
                    ? mission
                    : { ...mission, title: "Finish SSO rollout", column: "in_review" },
                ],
                next_cursor: null,
              },
            },
    },
  });

  await app.waitFor(mission.title);
  await app.press("label:Inbox");
  await app.keyboard.press("z");
  await app.waitFor("No matching Missions");
  await app.keyboard.press("backspace");
  await app.waitFor(mission.title);
  await app.type("id:plan-message", "Keep this draft");
  state = "offline";
  await app.wait(15_100);
  await app.waitFor("Mission list offline · retrying");
  expect(app.shows(mission.title)).toBe(true);
  expect(app.value("id:plan-message")).toBe("Keep this draft");

  state = "recovered";
  await app.wait(15_100);
  await app.waitFor("Finish SSO rollout");
  expect(app.shows("In Review")).toBe(true);
  expect(app.value("id:plan-message")).toBe("Keep this draft");
});

test("restores the saved Mission and falls back only on a confirmed missing response", async () => {
  let state: "offline" | "online" | "missing" = "offline";
  const missionUrl = origin + "/v1/missions/" + savedMission.mission_id;
  const app = await open("../../../App.tsx", {
    storage: { "sakti.workspace.conversation": savedMission.mission_id },
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: { body: { turns: [] } },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [board]: { body: { cards: [], next_cursor: null } },
      [missionUrl]: () => {
        if (state === "offline") return { error: "Connection lost" };
        if (state === "missing") return { status: 404, body: { code: "mission_not_found" } };
        return { body: savedMission };
      },
    },
  });

  await app.waitFor("Could not sync the Mission. Retrying…");
  state = "online";
  await app.waitFor("Proposal approved");
  state = "missing";
  await app.wait(5100);
  await app.waitFor("Start a conversation with Captain.");
  expect(app.requests().every(({ method }) => method === "GET")).toBe(true);
});

test("Alt+1 returns from a Mission to Captain", async () => {
  const app = await open("../../../App.tsx", {
    storage: { "sakti.workspace.conversation": savedMission.mission_id },
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: { body: { turns: [] } },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [board]: { body: { cards: [], next_cursor: null } },
      [origin + "/v1/missions/" + savedMission.mission_id]: { body: savedMission },
    },
  });

  await app.waitFor("Proposal approved");
  await app.keyboard.press("alt+1");
  await app.waitFor("Start a conversation with Captain.");
});
