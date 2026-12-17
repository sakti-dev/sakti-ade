import { expect, open, test } from "nsh/test";
import proposal from "~/fixtures/protocol/mission/proposal.json";
import approval from "~/fixtures/protocol/mission/approval.json";
import catalog from "~/fixtures/protocol/agent/catalog.json";
import preferences from "~/fixtures/protocol/agent/preferences.json";

const origin = "http://127.0.0.1:47735";
const list = origin + "/v1/mission-proposals?limit=50";

for (const colorScheme of ["light", "dark"] as const) {
  test(`assembled navigation preserves Plan draft and uses the real picker (${colorScheme})`, async () => {
    let reads = 0;
    const completed = {
      request_id: proposal.origin_request_id,
      user_text: "Implement the shared search feature.",
      assistant_text: "Ready to propose the shared outcome.",
      status: "completed",
      error_code: null,
      project_scope: [],
      exploration_id: null,
    };
    const mission = {
      ...approval.mission,
      leader_attempt: {
        ...approval.mission.leader_attempt,
        status: "completed",
        assistant_text: "Specify is ready.",
        error_code: null,
      },
    };
    const app = await open("../App.tsx", {
      width: 1000,
      height: 2800,
      colorScheme,
      clock: {},
      reducedMotion: true,
      network: {
        [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
        [origin + "/v1/plan"]: {
          body: {
            turns: [
              {
                ...completed,
                request_id: "44e52ddf-84b2-4236-b1da-f89b19724636",
                user_text: "What can we do today?",
                assistant_text: "We can improve search.",
              },
              completed,
            ],
          },
        },
        [origin + "/v1/projects"]: { body: { projects: [] } },
        [origin + "/v1/agents"]: { body: catalog },
        [origin + "/v1/agent-preferences"]: { body: preferences },
        [origin + "/v1/agent-profiles"]: { body: { profiles: [] } },
        [list]: () => ({ body: { proposals: ++reads === 1 ? [] : [proposal], next_cursor: null } }),
        ["POST " + origin + "/v1/mission-proposals/" + proposal.proposal_id + "/approval"]: {
          status: 201,
          body: approval,
        },
        [origin + "/v1/missions/" + mission.mission_id]: { body: mission },
      },
    });
    await app.waitFor("Ready to propose the shared outcome.");
    await app.type("id:plan-message", "Keep this unsent draft");
    const workspaceHeader = app.layout("id:workspace-header")!;
    await app.press("label:Settings");
    await app.waitFor("Default agent");
    await app.waitFor("label:Model and runtime: Choose model");
    const settingsHeader = app.layout("id:workspace-header")!;
    expect(settingsHeader.height).toBe(workspaceHeader.height);
    expect(app.layout("id:settings-pane")?.y).toBe(settingsHeader.y + settingsHeader.height);
    await app.press("Back to workspace");
    expect(app.value("id:plan-message")).toBe("Keep this unsent draft");
    await app.wait(1210);
    await app.waitFor("Create Mission");
    expect(app.texts().filter((value) => value === "Mission proposal").length).toBe(1);
    expect(app.shows("Check for proposals")).toBe(false);
    expect(app.requests().filter(({ url }) => url.includes("origin_request_id="))).toEqual([]);
    await app.press("Open proposal");
    await app.waitFor("Acceptance criteria");
    await app.press("role:tab[Captain]");
    await app.press("Create Mission");
    await app.waitFor("Specify is ready.");
    expect(app.texts()).toContain("Proposal approved");
    await app.press("Captain");
    expect(app.value("id:plan-message")).toBe("Keep this unsent draft");
    expect(app.requests().filter((r) => r.method === "POST").length).toBe(1);
  });
}
