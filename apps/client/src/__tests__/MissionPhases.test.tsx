import { expect, open, test } from "nsh/test";
import type { MissionTurn, SubmitMissionTurn } from "~/contracts/specify";
import catalog from "~/fixtures/protocol/agent/catalog.json";
import preview from "~/fixtures/protocol/build/preview.json";
import ready from "~/fixtures/protocol/build/ready.json";
import mission from "~/fixtures/protocol/mission/mission.json";
import conversation from "~/fixtures/protocol/specify/conversation.json";
import planTurn from "~/fixtures/protocol/exploration/legacy-turn.json";
import approvedSpec from "~/fixtures/protocol/specify/specification.json";
import { phaseLabel } from "~/domains/mission/useMissionLifecycle";

const origin = "http://127.0.0.1:47735";
const url = origin + "/v1/missions/" + mission.mission_id;
const references = url + "/specification/revisions/1/references";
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
  [references]: { body: { references: [] } },
};
const desktop = { width: 1120, height: 1200, platform: "linux" as const, clock: {} };
const saved = { "sakti.workspace.conversation": mission.mission_id };

const specificationFiles = {
  body: {
    references: [
      {
        id: "plan",
        source: {
          kind: "project",
          project_id: mission.projects[0].project_id,
          path: "docs/plan.md",
        },
        purpose: "implementation_plan",
        audience_project_ids: [],
        version: { kind: "snapshot", sha256: "1".repeat(64) },
        text: "Plan captured with the specification.",
      },
      {
        id: "criteria",
        source: { kind: "mission", name: "criteria.txt" },
        purpose: "acceptance_criteria",
        audience_project_ids: [],
        version: { kind: "snapshot", sha256: "2".repeat(64) },
        text: "Acceptance criteria captured separately.",
      },
    ],
  },
};

test("Mission pins Chat in a single strip while documents are open", async () => {
  const app = await open("../App.tsx", {
    ...desktop,
    storage: saved,
    network: {
      ...network,
      [url + "/lifecycle"]: noBuild,
      [url + "/specification"]: { body: approvedSpec },
      [url + "/build"]: noBuild,
      [references]: specificationFiles,
    },
  });
  const chat = "role:tab[Chat]";
  const specification = "role:tab[Specification]";
  await app.waitFor("id:mission-transcript");
  expect(app.shows(chat)).toBe(false);
  expect(app.shows(specification)).toBe(false);
  expect(app.shows("id:mission-header >> text:Open specification")).toBe(false);
  const plan = mission.projects[0].name + " / docs/plan.md";
  await app.press("id:specification-checkpoint-files >> label:" + plan);
  await app.waitFor("Plan captured with the specification.");
  await app.press(chat);
  await app.press("id:specification-checkpoint-files >> label:criteria.txt");
  await app.waitFor("Acceptance criteria captured separately.");
  expect(app.shows("role:tab[" + plan + " · revision 1]")).toBe(true);
  await app.press("label:Close " + plan + " · revision 1");
  await app.press("label:Close criteria.txt · revision 1");

  await app.press("id:specification-checkpoint-files >> label:Specification");
  await app.waitFor("Mission specification");
  expect(app.shows(chat)).toBe(true);
  expect(app.shows("label:Close Chat")).toBe(false);

  await app.press("label:Files");
  await app.waitFor("This project’s worktree has not been prepared.");
  expect(app.shows("Sample files")).toBe(false);
  expect(app.shows(specification)).toBe(true);
  expect(app.count(chat)).toBe(1);

  await app.press(chat);
  await app.waitFor("id:mission-transcript");
  await app.press("label:Close Specification");
  await app.waitFor("id:mission-transcript");
  expect(app.shows(chat)).toBe(false);
});

test("Specification stays with its Leader reply when the conversation advances", async () => {
  const [kickoff, followUp] = conversation.turns;
  const latest = {
    ...followUp,
    assistant_text: "The revision is ready for a closer look.",
    status: "completed",
  };
  const app = await open("../App.tsx", {
    ...desktop,
    storage: saved,
    network: {
      ...network,
      [url + "/lifecycle"]: noBuild,
      [url + "/specification"]: {
        body: {
          ...approvedSpec,
          current: { ...approvedSpec.current, origin: "leader", source_turn_id: kickoff.turn_id },
          approved_revision: null,
        },
      },
      [url + "/conversation"]: { body: { ...conversation, turns: [kickoff, latest] } },
    },
  });
  const card = "id:specification-checkpoint-files";
  await app.waitFor(card);
  await app.waitFor(latest.assistant_text);
  expect(app.layout(card)!.y).toBeGreaterThan(app.layout(kickoff.assistant_text)!.y);
  expect(app.layout(card)!.y).toBeLessThan(app.layout(latest.assistant_text)!.y);
});

test("Captain and Specify render their own saved tool activity", async () => {
  const toolActivity = (name: string, duration: number) => ({
    started_ms: 1000,
    ended_ms: 1000 + duration,
    calls: [{ ordinal: 1, kind: "other", name, path: null, status: "completed" }],
    truncated: false,
  });
  const app = await open("../App.tsx", {
    ...desktop,
    network: {
      ...network,
      [origin + "/v1/plan"]: {
        body: { turns: [{ ...planTurn, activity: toolActivity("list_missions", 3000) }] },
      },
      [url + "/lifecycle"]: noBuild,
      [url + "/specification"]: { body: approvedSpec },
      [url + "/build"]: noBuild,
      [url + "/conversation"]: {
        body: {
          ...conversation,
          turns: [
            conversation.turns[0],
            {
              ...conversation.turns[1],
              status: "completed",
              activity: toolActivity("request_build_approval", 5000),
            },
          ],
        },
      },
    },
  });
  await app.press("Worked for 3s");
  await app.press("list_missions");
  expect(app.texts().some((text) => text.includes('"tool": "list_missions"'))).toBe(true);
  await app.press("label:" + mission.brief.title);
  await app.press("Worked for 5s");
  await app.press("request_build_approval");
  expect(app.texts().some((text) => text.includes('"tool": "request_build_approval"'))).toBe(true);
  expect(app.shows("The shared contract")).toBe(true);
  expect(app.shows("list_missions")).toBe(false);
});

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
      [references]: specificationFiles,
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
  const plan = mission.projects[0].name + " / docs/plan.md";
  await app.waitFor("id:specification-checkpoint-files >> label:" + plan);
  expect(app.shows("id:specification-checkpoint-files >> text:criteria.txt")).toBe(true);
  await app.press("id:specification-checkpoint-files >> label:Specification");
  await app.waitFor("Approve specification revision 1");
  expect(app.shows("Review Build")).toBe(false);
  await app.press("Approve specification revision 1");
  await app.press("Review Build");
  await app.waitFor("id:build-review-specification-files >> label:" + plan);
  await app.press("id:build-review-specification-files >> label:Specification");
  await app.waitFor("role:tab[Specification · revision 1]");
  await app.press("role:tab[Chat]");
  await app.press("id:build-review-specification-files >> label:" + plan);
  await app.waitFor("Plan captured with the specification.");
  await app.press("role:tab[Chat]");
  await app.press("id:build-review-specification-files >> text:criteria.txt");
  await app.waitFor("Acceptance criteria captured separately.");
  await app.press("role:tab[Chat]");
  await app.waitFor("Approve Build for revision 1");
  expect(app.requests().filter((request) => request.method === "POST").length).toBe(1);
  await app.press("Approve Build for revision 1");
  await app.waitFor("Mission · Build");
  await app.waitFor("Orchestration");
  expect(app.shows("Worktrees ready")).toBe(false);
  expect(app.shows("View worktrees")).toBe(false);
  expect(app.shows("Back to Plan")).toBe(false);
  expect(app.shows("label:Reload Mission")).toBe(false);
  await app.press("Open specification");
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
  await app.waitFor("Orchestration");
  await app.waitFor("label:Message Leader");
  expect(app.enabled("label:Stop Leader")).toBe(true);
  for (const [index, next] of (["verify", "in_review", "done"] as const).entries()) {
    current = phase(next, index + 2);
    await app.wait(5100);
    await app.waitFor("Mission · " + phaseLabel[next]);
    expect(app.shows("Worktrees ready")).toBe(false);
    expect(app.shows("label:Message Leader")).toBe(true);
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
  await app.waitFor("Orchestration");
  current = phase("build", 1);
  await app.wait(5100);
  await app.waitFor("Could not refresh the Mission phase.");
  expect(app.shows("Mission · Verify")).toBe(true);
  expect(app.shows("Mission · Specify")).toBe(false);
});

test("Mission Leader messaging in Build and Verify", async () => {
  let current: "build" | "verify" = "build";
  const submitted: string[] = [];
  const messages: MissionTurn[] = [];
  let lag = false;
  const input = "label:Message Leader";
  const key = "sakti.leader." + mission.mission_id + "." + conversation.conversation_id;
  const launch = (storage: Record<string, string>) =>
    open("../App.tsx", {
      ...desktop,
      storage,
      network: {
        ...network,
        [origin + "/v1/agents"]: { body: catalog },
        [url]: () => ({ body: { ...mission, phase: current } }),
        [url + "/lifecycle"]: () => phase(current, current === "build" ? 1 : 2),
        [url + "/specification"]: { body: approvedSpec },
        [url + "/build"]: { body: ready },
        [url + "/work-slices"]: {
          body: { build_id: ready.build_id, graph_state: "planning", slices: [] },
        },
        [url + "/conversation"]: () => ({
          body: {
            ...conversation,
            turns: [conversation.turns[0], ...(lag ? messages.slice(0, 1) : messages)],
          },
        }),
        ["POST " + url + "/turns"]: (request) => {
          submitted.push(request.body!);
          const body: SubmitMissionTurn = JSON.parse(request.body!);
          const existing = messages.find((turn) => turn.request_id === body.request_id);
          if (existing) {
            lag = false;
            return { status: 200, body: existing };
          }
          const build = current === "build";
          const turn: MissionTurn = {
            origin: "message",
            turn_id: build
              ? "00000020-1111-4111-8111-111111111111"
              : "00000021-1111-4111-8111-111111111111",
            request_id: body.request_id,
            user_text: body.text,
            selection: body.selection ?? conversation.default_selection,
            assistant_text: build ? "Build partial" : "**Verify response**",
            status: build ? "running" : "completed",
            error_code: null,
          };
          messages.push(turn);
          if (build) return { status: 202, body: turn };
          lag = true;
          return { error: "Lost Verify response" };
        },
      },
    });

  const app = await launch(saved);
  await app.waitFor("Mission · Build");
  await app.waitFor("Specify is ready.");
  await app.waitFor("Orchestration");
  expect(app.shows("Leader messaging is unavailable during this phase.")).toBe(false);
  await app.type(input, "  Preserve API signatures  ");
  await app.press("id:composer-send");
  await app.waitFor("Build partial");
  expect(app.enabled("label:Stop Leader")).toBe(true);
  expect(JSON.parse(submitted[0]).selection).toBe(null);
  expect(JSON.parse(submitted[0]).text).toBe("  Preserve API signatures  ");
  messages[0] = { ...messages[0], status: "completed", assistant_text: "**Build response**" };
  await app.wait(800);
  await app.waitFor("Build response");
  current = "verify";
  await app.wait(5100);
  await app.waitFor("Mission · Verify");
  expect(app.shows("Leader messaging is unavailable during this phase.")).toBe(false);
  await app.press("label:Model and runtime: Mistral Vibe");
  await app.waitFor("label:Search models");
  await app.press("role:option[Runtime default model]");
  await app.keyboard.press("escape");
  await app.type(input, "  Check the headers  ");
  await app.press("id:composer-send");
  await app.waitFor("Retry same request");
  expect(app.value(input)).toBe("  Check the headers  ");
  expect(JSON.parse(submitted[1]).selection).toEqual(mission.leader_selection);
  const pending = { ...app.storage() };
  expect(pending[key]).toBe(submitted[1]);
  app.dispose();

  const reopened = await launch({ ...pending });
  await reopened.waitFor("Retry same request");
  expect(reopened.value(input)).toBe("  Check the headers  ");
  expect(submitted.length).toBe(2);
  await reopened.press("Retry same request");
  await reopened.waitFor("Verify response");
  await reopened.waitFor("Build response");
  await reopened.waitFor("Orchestration");
  expect(submitted.length).toBe(3);
  expect(submitted[2]).toBe(submitted[1]);
  expect(messages.length).toBe(2);
  await reopened.waitUntil(() => reopened.storage()[key] === "");
  await reopened.press("Open specification");
  await reopened.waitFor("Approved · revision 1");
  expect(reopened.shows("Edit specification")).toBe(false);
  expect(reopened.requests().filter(({ method }) => method === "POST").length).toBe(1);
  reopened.dispose();

  // A crash between Host acceptance and clearing local storage also must not resend.
  const recovered = await launch(pending);
  await recovered.waitFor("Verify response");
  expect(recovered.shows("Retry same request")).toBe(false);
  expect(recovered.value(input)).toBe("");
  expect(submitted.length).toBe(3);
});

test("Leader capability fails closed on older Hosts and follows reconnect and review", async () => {
  let capability: boolean | undefined;
  let online = true;
  let closed = false;
  const app = await open("../App.tsx", {
    ...desktop,
    storage: saved,
    network: {
      ...network,
      [url + "/lifecycle"]: () => (closed ? phase("in_review", 2) : phase("verify", 1)),
      [url + "/specification"]: { body: approvedSpec },
      [url + "/build"]: { body: ready },
      [url + "/conversation"]: () =>
        online
          ? {
              body: {
                ...conversation,
                can_message_leader: capability,
                turns: [conversation.turns[0]],
              },
            }
          : { error: "Host unavailable" },
      ["POST " + url + "/turns"]: () => {
        closed = true;
        capability = false;
        return { status: 409, body: { code: "leader_messaging_closed" } };
      },
    },
  });
  await app.waitFor("The Host isn’t accepting new Leader messages.");
  expect(app.enabled("id:specify-message")).toBe(false);
  capability = true;
  await app.wait(5100);
  await app.waitUntil(() => app.enabled("id:specify-message"));
  await app.type("label:Message Leader", "Keep this feedback");
  online = false;
  await app.wait(5100);
  await app.waitFor("Could not refresh the Mission conversation. Retrying…");
  expect(app.enabled("id:composer-send")).toBe(false);
  online = true;
  await app.wait(2100);
  await app.waitUntil(() => app.enabled("id:composer-send"));
  await app.press("id:composer-send");
  await app.waitFor("Mission · In Review");
  await app.waitFor("The Mission phase changed. The Host did not accept this request.");
  await app.waitFor("The Host isn’t accepting new Leader messages.");
  expect(app.value("label:Message Leader")).toBe("Keep this feedback");
  expect(app.enabled("label:Message Leader")).toBe(false);
  expect(app.enabled("id:composer-send")).toBe(false);
  expect(app.shows("id:mission-composer-dock >> label:Context usage")).toBe(true);
  expect(app.requests().filter(({ method }) => method === "POST").length).toBe(1);
});

test("Work Slice clicks open one tab per attempt and Worker writes preserve their request identity", async () => {
  const api = "2b4e626e-efaa-4e77-8fa2-bb26e114c07c";
  const ui = "7e5ac027-ca47-4b49-9991-e252a556f78f";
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
  const app = await open("../App.tsx", {
    ...desktop,
    storage: saved,
    network: {
      ...network,
      [url + "/lifecycle"]: phase("build", 1),
      [url + "/specification"]: { body: approvedSpec },
      [url + "/build"]: { body: ready },
      [url + "/conversation"]: {
        body: {
          ...conversation,
          turns: [
            conversation.turns[0],
            ...Array.from({ length: 16 }, (_, index) => ({
              ...conversation.turns[1],
              turn_id: "07214944-a2f7-4b6e-bd24-" + String(index).padStart(12, "0"),
              request_id: "e56eff33-adbf-4abc-b921-" + String(index).padStart(12, "0"),
              status: "completed",
              error_code: null,
              user_text: "Question " + (index + 1),
              assistant_text: "Mission reply " + (index + 1),
            })),
          ],
        },
      },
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
      [url + "/git?attempt=" + api]: {
        body: {
          mission_id: mission.mission_id,
          incomplete: false,
          projects: [
            {
              project_id: mission.projects[0].project_id,
              name: mission.projects[0].name,
              status: "not_ready",
              changes: null,
              workers: [
                {
                  attempt_id: api,
                  title: "API contract",
                  changes: {
                    integrated: { entries: [], incomplete: false },
                    staged: { entries: [], incomplete: false },
                    unstaged: { entries: [], incomplete: false },
                    untracked: {
                      incomplete: false,
                      entries: [
                        {
                          path: "tests/sign-in.test.ts",
                          path_hex: "74657374732f7369676e2d696e2e746573742e7473",
                          kind: "added",
                          content: { kind: "unavailable" },
                        },
                      ],
                    },
                  },
                },
              ],
            },
          ],
        },
      },
      [apiRoot + suffix(api)]: () => {
        const chat = response("api", api, !finished, "## API started");
        const first = {
          ...chat.replies[0],
          activity: {
            started_ms: 1_000,
            ended_ms: 9_000,
            calls: [
              { ordinal: 1, kind: "edit", path: "src/sign-in.ts", status: "completed" },
              { ordinal: 2, kind: "write", path: "tests/sign-in.test.ts", status: "completed" },
            ],
            truncated: false,
          },
        };
        const receipt = sent[1];
        return {
          body: receipt
            ? {
                ...chat,
                messages: [{ ...receipt, sequence: 1, status: "replied", reply_generation: 26 }],
                replies: Array.from({ length: 25 }, (_, i) =>
                  i === 0 ? first : reply(i + 1, "API update " + (i + 1)),
                ),
                next_reply_cursor: 25,
              }
            : { ...chat, replies: [first] },
        };
      },
      [apiRoot + suffix(api, 25, 1)]: () => ({
        body: {
          ...response("api", api, !finished, ""),
          replies: [reply(26, "**Checks passed.**", 1)],
        },
      }),
      [uiRoot + suffix(ui)]: { body: response("desktop", ui, true, "Desktop started.") },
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
  await app.waitFor("Mission reply 16");
  const transcript = "id:mission-transcript";
  const graph = "id:work-slice-graph";
  const latest = app.layout("Mission reply 16")!;
  const graphAtLatest = app.layout(graph)!;
  expect(graphAtLatest.y).toBeGreaterThanOrEqual(latest.y + latest.height);
  await app.scroll(transcript, -300);
  await app.waitUntil(() => (app.layout(graph)?.y ?? Infinity) > graphAtLatest.y);
  await app.scroll(transcript, 500);
  await app.press("label:Open Worker: API contract");
  await app.waitFor("API started");
  await app.press("Worked for 8s");
  await app.press("Edit file · src/sign-in.ts");
  expect(app.texts().some((text) => text.includes('"path": "src/sign-in.ts"'))).toBe(true);
  await app.press("Worked for 8s");
  await app.waitFor("label:View diff for tests/sign-in.test.ts");
  expect(app.shows("API started")).toBe(true);
  const apiComposer = "id:worker-message-" + api;
  const apiDock = "id:worker-composer-" + api;
  expect(app.shows(apiDock + " >> text:Ask anything. @ files, $ skills, / commands")).toBe(true);
  expect(app.shows(apiDock + " >> label:Permissions")).toBe(true);
  await app.type(apiComposer, "Run API checks.");
  await app.press("id:composer-send");
  await app.waitFor("Retry same Worker request");
  await app.press("Retry same Worker request");
  await app.waitFor("Checks passed.");
  expect(sent.length).toBe(2);
  expect(sent[0]).toEqual(sent[1]);
  expect(sent[0].attempt_id).toBe(api);
  expect(app.requests().some(({ url }) => url === apiRoot + suffix(api, 25, 1))).toBe(true);

  await app.press("role:tab[Chat]");
  await app.press("label:Open Worker: Desktop sign-in");
  await app.waitFor("Desktop started.");
  await app.type("id:worker-message-" + ui, "Retain the Desktop draft");
  await app.press("role:tab[Chat]");
  await app.press("label:Open Worker: API contract");
  expect(app.texts().filter((text) => text === "API contract").length).toBe(1);
  expect(app.shows("Attempts")).toBe(false);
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
