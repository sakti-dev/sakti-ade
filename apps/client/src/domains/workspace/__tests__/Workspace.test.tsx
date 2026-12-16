import { expect, open, test } from "nsh/test";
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

test("Files uses native tree navigation and preserves open tabs and the Captain draft", async () => {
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
  const callback = "role:treeitem[callback.ts]";
  const callbackTab = "role:tab[API / src/auth/callback.ts]";
  const desktopTab = "role:tab[Desktop / src/views/SignIn.tsx]";

  await app.type("id:plan-message", "Keep this draft");
  await app.press("label:Files");
  await app.waitFor("role:tree[API files]");
  expect(app.shows(callback)).toBe(false);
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
  await app.type("label:Search files", "signin");
  await app.waitFor("role:treeitem[SignIn.tsx]");
  await app.press("text:SignIn.tsx");
  await app.waitFor(desktopTab);

  await app.press("label:Inbox");
  expect(app.value("id:plan-message")).toBe("Keep this draft");
  await app.press("label:Files");
  expect(app.value("label:Search files")).toBe("signin");
  await app.press("label:Close Desktop / src/views/SignIn.tsx");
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
      [origin + "/v1/projects"]: { body: { projects: [] } },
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

test("Context shows prompt sections and expandable JSON while preserving the Inbox draft", async () => {
  const missionUrl = origin + "/v1/missions/" + savedMission.mission_id;
  const app = await open("../../../App.tsx", {
    width: 1120,
    height: 850,
    platform: "linux",
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/plan"]: { body: { turns: [] } },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [board]: {
        body: { cards: [{ ...mission, mission_id: savedMission.mission_id }], next_cursor: null },
      },
      [missionUrl]: { body: savedMission },
      [missionUrl + "/lifecycle"]: { status: 404, body: { code: "build_not_found" } },
    },
  });
  await app.type("id:plan-message", "Keep this draft");
  await app.press("label:Context");
  await app.waitFor("Prompt breakdown");
  await app.waitFor("Captain · Pi · GPT-6 Luna · Global");
  expect(app.shows("id:plan-message")).toBe(false);
  const tool = "role:button[list_projects JSON]";
  const hasPayload = () => app.texts().some((text) => text.includes('"arguments": {}'));
  await app.press("role:tab[History]");
  expect(hasPayload()).toBe(false);
  await app.press(tool);
  expect(app.accessibility(tool)?.expanded).toBe(true);
  expect(hasPayload()).toBe(true);
  await app.press(tool);
  expect(hasPayload()).toBe(false);
  await app.press("role:tab[References]");
  await app.waitFor("No references included.");
  await app.press("label:Inbox");
  expect(app.value("id:plan-message")).toBe("Keep this draft");

  await app.press("label:" + mission.title);
  await app.waitFor("Mission · Specify");
  await app.press("label:Context");
  await app.waitFor("Leader · Pi · GPT-6 Luna · API · Desktop");
  expect(app.shows("Mission · Specify")).toBe(false);
  await app.press("role:tab[References]");
  await app.press("label:Open reference: API / src/auth/callback.ts");
  await app.waitFor("role:tab[API / src/auth/callback.ts]");
  await app.press("label:Inbox");
  await app.waitFor("Mission · Specify");
  expect(app.requests().every((request) => request.method === "GET")).toBe(true);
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
  expect(app.shows("id:mission-preview >> text:API · Desktop")).toBe(false);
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

  await app.waitFor("Invalid or unavailable Mission response. Reload to try again.");
  state = "online";
  await app.press("Reload Mission");
  await app.waitFor("Conversation: " + savedMission.conversation_id);
  state = "missing";
  await app.press("Reload Mission");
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

  await app.waitFor("Conversation: " + savedMission.conversation_id);
  await app.keyboard.press("alt+1");
  await app.waitFor("Start a conversation with Captain.");
});
