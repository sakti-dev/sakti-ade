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

test("Work Slice clicks open one tab per attempt and Worker writes preserve their request identity", async () => {
  const api = "2b4e626e-efaa-4e77-8fa2-bb26e114c07c";
  const ui = "7e5ac027-ca47-4b49-9991-e252a556f78f";
  const old = "f22465ec-8b8b-4f2b-9b5b-89293719556b";
  const apiRoot = url + "/work-slices/api";
  const uiRoot = url + "/work-slices/desktop";
  const suffix = (attempt: string, afterReply = 0, afterMessage = 0) =>
    "/chat?attempt_id=" +
    attempt +
    "&after_message=" +
    afterMessage +
    "&after_reply=" +
    afterReply +
    "&limit=25";
  let finished = false;
  const sent: { attempt_id: string; request_id: string; text: string }[] = [];
  const finishes: string[] = [];
  const scope = (slice: string) => ({
    mission_id: mission.mission_id,
    build_id: ready.build_id,
    slice_id: slice,
  });
  const reply = (generation: number, text: string, message_sequence: number | null = null) => ({
    generation,
    text,
    message_sequence,
    running: false,
    error_code: null,
  });
  const response = (slice: string, attempt: string, can_send: boolean, text: string) => ({
    ...scope(slice),
    attempt_id: attempt,
    chat_state: can_send ? "open" : "closed",
    can_send,
    messages: [],
    replies: [reply(1, text)],
    next_message_cursor: null,
    next_reply_cursor: null,
  });
  const summary = (id: string, state: string) => ({
    attempt_id: id,
    preparation_state: "prepared",
    worker_state: state,
    error_code: null,
    integrated: false,
  });
  const app = await open("../App.tsx", {
    ...desktop,
    storage: saved,
    network: {
      ...network,
      [url + "/lifecycle"]: phase("build", 1),
      [url + "/specification"]: { body: approvedSpec },
      [url + "/build"]: { body: ready },
      [url + "/work-slices"]: {
        body: {
          build_id: ready.build_id,
          graph_state: "ready",
          slices: [
            {
              id: "api",
              title: "API contract",
              project_id: mission.projects[0].project_id,
              depends_on: [],
              state: "prepared",
              attempt: { attempt_id: api, error_code: null },
            },
            {
              id: "desktop",
              title: "Desktop sign-in",
              project_id: mission.projects[1].project_id,
              depends_on: ["api"],
              state: "prepared",
              attempt: { attempt_id: ui, error_code: null },
            },
          ],
        },
      },
      [apiRoot + suffix(api)]: () => {
        const chat = response("api", api, !finished, "## API started");
        const receipt = sent[1];
        return {
          body: receipt
            ? {
                ...chat,
                messages: [{ ...receipt, sequence: 1, status: "replied", reply_generation: 26 }],
                replies: Array.from({ length: 25 }, (_, i) =>
                  reply(i + 1, i === 0 ? "## API started" : "API update " + (i + 1)),
                ),
                next_reply_cursor: 25,
              }
            : chat,
        };
      },
      [apiRoot + suffix(api, 25, 1)]: () => ({
        body: {
          ...response("api", api, !finished, ""),
          replies: [reply(26, "**Checks passed.**", 1)],
        },
      }),
      [uiRoot + suffix(ui)]: { body: response("desktop", ui, true, "Desktop started.") },
      [apiRoot + suffix(old)]: {
        body: response("api", old, false, "Partial reply from the old attempt."),
      },
      [apiRoot + "/attempts"]: {
        body: {
          ...scope("api"),
          current: summary(api, "running"),
          previous: [summary(old, "interrupted")],
          next_cursor: null,
        },
      },
      ["POST " + apiRoot + "/chat/messages"]: (req) => {
        const input = JSON.parse(req.body!);
        sent.push(input);
        return sent.length === 1
          ? { error: "Response lost" }
          : {
              status: 200,
              body: { ...input, sequence: 1, status: "queued", reply_generation: null },
            };
      },
      ["POST " + apiRoot + "/chat/finish"]: (req) => {
        const input = JSON.parse(req.body!);
        finishes.push(input.attempt_id);
        finished = true;
        return { status: 202, body: input };
      },
    },
  });
  await app.press("label:Open Worker: API contract");
  await app.waitFor("API started");
  const apiComposer = "id:worker-message-" + api;
  await app.type(apiComposer, "Run API checks.");
  await app.press("id:composer-send");
  await app.waitFor("Retry same Worker request");
  await app.press("Retry same Worker request");
  await app.waitFor("Checks passed.");
  expect(sent.length).toBe(2);
  expect(sent[0]).toEqual(sent[1]);
  expect(sent[0].attempt_id).toBe(api);
  expect(app.requests().some(({ url }) => url === apiRoot + suffix(api, 25, 1))).toBe(true);

  await app.press("role:tab[Mission]");
  await app.press("label:Open Worker: Desktop sign-in");
  await app.waitFor("Desktop started.");
  await app.type("id:worker-message-" + ui, "Retain the Desktop draft");
  await app.press("role:tab[Mission]");
  await app.press("label:Open Worker: API contract");
  expect(app.texts().filter((text) => text === "API contract").length).toBe(2);
  await app.press("Attempts");
  await app.press("Previous attempt 1 · interrupted");
  await app.waitFor("Partial reply from the old attempt.");
  expect(app.shows("label:Message Worker")).toBe(false);
  await app.press("role:tab[Worker: API contract]");
  await app.press("Finish Worker chat");
  expect(finishes).toEqual([]);
  await app.press("Confirm finish");
  await app.waitFor("Chat finished");
  expect(finishes).toEqual([api]);
  expect(app.shows(apiComposer)).toBe(false);
  await app.press("role:tab[Worker: Desktop sign-in]");
  expect(app.value("id:worker-message-" + ui)).toBe("Retain the Desktop draft");
  await app.press("label:Close Worker: Desktop sign-in");
  expect(app.requests().filter((entry) => entry.method === "POST").length).toBe(3);
});
