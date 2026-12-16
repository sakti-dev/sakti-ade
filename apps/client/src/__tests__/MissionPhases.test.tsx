import { expect, open, test } from "nsh/test";
import preview from "~/fixtures/protocol/build/preview.json";
import ready from "~/fixtures/protocol/build/ready.json";
import mission from "~/fixtures/protocol/mission/mission.json";
import conversation from "~/fixtures/protocol/specify/conversation.json";
import approvedSpec from "~/fixtures/protocol/specify/specification.json";
import { phaseLabel } from "~/domains/mission/useMissionLifecycle";

const origin = "http://127.0.0.1:47735";
const url = origin + "/v1/missions/" + mission.mission_id;
const noBuild = { status: 404, body: { code: "build_not_found" } };
const network = {
  [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
  [origin + "/v1/plan"]: { body: { turns: [] } },
  [origin + "/v1/projects"]: { body: { projects: [] } },
  [origin + "/v1/missions?view=board&limit=100"]: {
    body: {
      cards: [
        {
          mission_id: mission.mission_id,
          title: mission.brief.title,
          column: "in_progress",
          projects: mission.projects,
          needs_attention: false,
        },
      ],
      next_cursor: null,
    },
  },
  [url]: { body: mission },
  [url + "/conversation"]: { body: conversation },
};
const desktop = { width: 1120, height: 1200, platform: "linux" as const, clock: {} };
const saved = { "sakti.workspace.conversation": mission.mission_id };

function phase(phase: keyof typeof phaseLabel, version: number) {
  return {
    body: {
      phase,
      version,
      round: 1,
      review_id: null,
      blocker: null,
      resume_required: false,
      build: {
        mission_id: mission.mission_id,
        build_id: ready.build_id,
        spec_revision: ready.specification_revision,
      },
    },
  };
}

test("Inbox opens Specify and requires separate approvals for specification and Build", async () => {
  let approved = false;
  let built = false;
  const app = await open("../App.tsx", {
    ...desktop,
    network: {
      ...network,
      [url + "/lifecycle"]: () => (built ? phase("build", 1) : noBuild),
      [url + "/specification"]: () => ({
        body: approved ? approvedSpec : { ...approvedSpec, approved_revision: null },
      }),
      ["POST " + url + "/specification/approval"]: (req) => {
        expect(JSON.parse(req.body!).revision).toBe(1);
        approved = true;
        return { body: approvedSpec.current };
      },
      [url + "/build"]: () => (built ? { body: ready } : noBuild),
      [url + "/build-preview"]: { body: preview },
      ["POST " + url + "/build"]: (req) => {
        const request = JSON.parse(req.body!);
        expect(request.specification_revision).toBe(1);
        expect(request.projects).toEqual(preview.projects);
        built = true;
        return { status: 202, body: ready };
      },
    },
  });

  await app.press("label:" + mission.brief.title);
  await app.waitFor("Mission · Specify");
  await app.press("Specification");
  await app.waitFor("Approve specification revision 1");
  expect(app.shows("Review Build")).toBe(false);
  await app.press("Approve specification revision 1");
  await app.press("Review Build");
  await app.waitFor("Approve Build for revision 1");
  expect(app.requests().filter((request) => request.method === "POST").length).toBe(1);
  await app.press("Approve Build for revision 1");
  await app.waitFor("Mission · Build");
  await app.waitFor("Worktrees ready");
  await app.press("View specification");
  await app.waitFor("Approved · revision 1");
  expect(app.shows("Edit specification")).toBe(false);
  expect(app.requests().filter((request) => request.method === "POST").length).toBe(2);
});

test("reopens the recorded Build and follows later Host phases without submitting work", async () => {
  let current = phase("build", 1);
  const app = await open("../App.tsx", {
    ...desktop,
    storage: saved,
    network: {
      ...network,
      [url + "/lifecycle"]: () => current,
      [url + "/specification"]: { body: approvedSpec },
      [url + "/build"]: { body: ready },
    },
  });
  await app.waitFor("Mission · Build");
  await app.waitFor("Worktrees ready");
  for (const [index, next] of (["verify", "in_review", "done"] as const).entries()) {
    current = phase(next, index + 2);
    await app.press("Reload Mission");
    await app.waitFor("Mission · " + phaseLabel[next]);
    expect(app.shows("Worktrees ready")).toBe(true);
  }
  expect(app.requests().every((request) => request.method === "GET")).toBe(true);
  expect(app.requests().some((request) => request.url === url + "/build-preview")).toBe(false);
});

test("reopens in Verify and retains that phase through a stale Host response", async () => {
  let current = phase("verify", 2);
  const app = await open("../App.tsx", {
    ...desktop,
    storage: saved,
    network: {
      ...network,
      [url + "/lifecycle"]: () => current,
      [url + "/specification"]: { body: approvedSpec },
      [url + "/build"]: { body: ready },
    },
  });
  await app.waitFor("Mission · Verify");
  await app.waitFor("Worktrees ready");
  current = phase("build", 1);
  await app.press("Reload Mission");
  await app.waitFor("Could not refresh the Mission phase.");
  expect(app.shows("Mission · Verify")).toBe(true);
  expect(app.shows("Mission · Specify")).toBe(false);
});
