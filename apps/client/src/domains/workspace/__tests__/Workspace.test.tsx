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
