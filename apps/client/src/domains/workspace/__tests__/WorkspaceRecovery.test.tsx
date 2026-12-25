import { expect, open, test } from "nsh/test";
import type { RecoveryItem, RecoveryTarget, ResumeAll } from "~/contracts/workspace-recovery";
import mission from "~/fixtures/protocol/mission/mission.json";
import conversation from "~/fixtures/protocol/specify/conversation.json";
import emptySpecification from "~/fixtures/protocol/specify/spec-empty.json";
import { uuid } from "~/domains/mission/wire";

const origin = "http://127.0.0.1:47735";
const list = origin + "/v1/workspace/recovery";
const post = "POST " + list + "/resume-all";
const key = "sakti.workspace.recovery.v1." + origin;
const id = (n: number) => "00000000-0000-4000-8000-" + String(n).padStart(12, "0");
const target = (n: number, attempt = n + 20): RecoveryTarget => ({
  scope: "onboarding",
  mission_id: id(n),
  attempt_id: id(attempt),
});
const row = (n: number, title: string): RecoveryItem => ({
  ...target(n),
  title,
  state: "resumable",
  reason: null,
});
const first = row(1, "API setup");
const second = { ...row(2, "Captain"), scope: "captain" as const };
const third = { ...row(3, "Mission leader"), scope: "leader" as const };
const blocked: RecoveryItem = {
  ...row(4, "Mobile setup"),
  state: "blocked",
  reason: "Sign in first.",
};
const desktop = {
  width: 1120,
  height: 800,
  platform: "linux" as const,
  reducedMotion: true,
  clock: {},
};
const network = {
  [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
  [origin + "/v1/plan"]: { body: { turns: [] } },
  [origin + "/v1/projects"]: {
    body: {
      projects: [
        { project_id: id(41), name: "API", root_path: "/repo/api" },
        { project_id: id(42), name: "Desktop", root_path: "/repo/desktop" },
      ],
    },
  },
  [origin + "/v1/missions?view=board&limit=100"]: { body: { cards: [], next_cursor: null } },
};

test("workspace recovery freezes the observed targets across navigation, loss and explicit replay after reopen", async () => {
  const bodies: string[] = [];
  const launches = new Set<string>();
  // Later roles can be displayed by a future Client but are never ours to resume.
  let current = [first, second, third, blocked, { ...row(5, "Other role"), scope: "future_role" }];
  const launch = (storage: Record<string, string>) =>
    open("../../../App.tsx", {
      ...desktop,
      storage,
      network: {
        ...network,
        [list]: () => ({ body: { items: current } }),
        [post]: (req) => {
          const request: ResumeAll = JSON.parse(req.body!);
          bodies.push(req.body!);
          launches.add(request.request_id);
          if (bodies.length === 1) {
            // Host accepted the request. A new attempt and new Mission replace the visible set.
            current = [{ ...first, attempt_id: id(98) }, blocked, row(6, "New setup")];
            return { error: "Lost response" };
          }
          return {
            body: {
              request_id: request.request_id,
              results: [
                { ...target(1), outcome: "resumed", reason: null },
                { ...target(2), scope: "captain", outcome: "stale", reason: "Attempt changed." },
                {
                  ...target(3),
                  scope: "leader",
                  outcome: "blocked",
                  reason: "Credentials expired.",
                },
              ],
            },
          };
        },
      },
    });
  const app = await launch({});
  await app.waitFor("Workspace recovery · 3 eligible");
  await app.waitFor("Mobile setup · Blocked: Sign in first.");
  expect(app.shows("Other role · Eligible")).toBe(false);
  await app.type("id:plan-message", "Keep my draft");
  await app.press("role:tab[Desktop]");
  await app.press("label:Settings");
  await app.waitFor("Workspace recovery · 3 eligible");
  await app.press("id:workspace-recovery >> text:Dismiss");
  await app.waitFor("Show workspace recovery");
  await app.wait(5100);
  await app.press("Back to workspace");
  await app.press("Show workspace recovery");
  expect(app.value("id:plan-message")).toBe("Keep my draft");
  expect(app.accessibility("role:tab[Desktop]")?.selected).toBe(true);
  expect(bodies.length).toBe(0);
  await app.press("Resume All");
  await app.waitFor("Retry same request");
  expect(app.value("id:plan-message")).toBe("Keep my draft");
  expect(app.accessibility("role:tab[Desktop]")?.selected).toBe(true);
  const saved = { ...app.storage() };
  expect(saved[key]).toBe(bodies[0]);
  const submitted = JSON.parse(bodies[0]);
  expect(uuid(submitted.request_id)).toBe(true);
  expect(submitted).toEqual({
    request_id: submitted.request_id,
    items: [target(1), { ...target(2), scope: "captain" }, { ...target(3), scope: "leader" }],
  });
  app.dispose();

  const reopened = await launch(saved);
  await reopened.waitFor("Workspace recovery · 2 eligible");
  await reopened.waitFor("Original request: 3 targets. New items are not included.");
  await reopened.wait(5100);
  expect(bodies.length).toBe(1);
  await reopened.press("Retry same request");
  await reopened.waitFor("Mission " + id(1) + " · Recovery accepted");
  await reopened.waitFor("Captain · Stale: Attempt changed.");
  await reopened.waitFor("Mission " + id(3) + " · Blocked: Credentials expired.");
  await reopened.waitFor("Mobile setup · Blocked: Sign in first.");
  await reopened.waitFor("New setup · Eligible");
  await reopened.waitUntil(() => reopened.storage()[key] === "");
  expect(bodies).toEqual([saved[key], saved[key]]);
  expect(launches.size).toBe(1);
  reopened.dispose();
});

test("workspace recovery retains the last confirmed blockers on a transient GET and never submits a blocked list", async () => {
  let fail = false;
  let empty = false;
  const app = await open("../../../App.tsx", {
    ...desktop,
    network: {
      ...network,
      [list]: () =>
        fail
          ? { status: 503, body: { message: "Host busy" } }
          : { body: { items: empty ? [] : [blocked] } },
    },
  });
  await app.waitFor("Mobile setup · Blocked: Sign in first.");
  expect(app.enabled("Resume All")).toBe(false);
  fail = true;
  await app.wait(5100);
  await app.waitFor("Showing the last confirmed list.");
  expect(app.shows("Mobile setup · Blocked: Sign in first.")).toBe(true);
  await app.press("id:workspace-recovery >> text:Dismiss");
  await app.press("Show workspace recovery");
  expect(app.enabled("Resume All")).toBe(false);
  fail = false;
  empty = true;
  await app.wait(5100);
  await app.waitUntil(() => !app.shows("id:workspace-recovery"));
  expect(app.shows("Show workspace recovery")).toBe(false);
  expect(app.requests().every((req) => req.method === "GET")).toBe(true);
  app.dispose();
});

test("workspace recovery keeps mismatched receipts and 503 unconfirmed; a valid conflict resolves and refreshes", async () => {
  const bodies: string[] = [];
  let cleared = false;
  const app = await open("../../../App.tsx", {
    ...desktop,
    network: {
      ...network,
      [list]: () => ({ body: { items: cleared ? [] : [first] } }),
      [post]: (req) => {
        const request: ResumeAll = JSON.parse(req.body!);
        bodies.push(req.body!);
        if (bodies.length === 1) return { status: 503, body: { message: "Busy." } };
        if (bodies.length === 2)
          return {
            body: {
              request_id: request.request_id,
              results: [{ ...target(1, 99), outcome: "resumed", reason: null }],
            },
          };
        if (bodies.length === 3)
          return {
            body: {
              request_id: id(90),
              results: [{ ...target(1), outcome: "resumed", reason: null }],
            },
          };
        if (bodies.length === 4) return { body: { request_id: request.request_id, results: [] } };
        if (bodies.length === 5)
          return {
            body: {
              request_id: request.request_id,
              results: [{ ...target(1), scope: "leader", outcome: "resumed", reason: null }],
            },
          };
        cleared = true;
        return { status: 409, body: { message: "Different targets already recorded." } };
      },
    },
  });
  await app.waitFor("Workspace recovery · 1 eligible");
  await app.press("Resume All");
  for (let n = 1; n <= 5; n++) {
    await app.waitFor("Retry same request");
    expect(app.storage()[key]).toBe(bodies[0]);
    expect(bodies.length).toBe(n);
    await app.press("Retry same request");
  }
  await app.waitFor("Different targets already recorded.");
  await app.waitFor("Workspace recovery · 0 eligible");
  await app.waitUntil(() => app.storage()[key] === "");
  expect(app.shows("Retry same request")).toBe(false);
  expect(new Set(bodies).size).toBe(1);
  app.dispose();
});

test("workspace recovery is quiet on an older Host", async () => {
  const app = await open("../../../App.tsx", {
    ...desktop,
    network: {
      ...network,
      [list]: { status: 404, body: { message: "Not found" } },
    },
  });
  await app.waitFor("id:plan-message");
  await app.waitUntil(() => app.requests().some((req) => req.url === list));
  expect(app.shows("id:workspace-recovery")).toBe(false);
  expect(app.shows("Show workspace recovery")).toBe(false);
  expect(app.requests().every((req) => req.method === "GET")).toBe(true);
  app.dispose();
});

test("workspace recovery rapid activation leaves the current Mission open and sends at most one request", async () => {
  const missionUrl = origin + "/v1/missions/" + mission.mission_id;
  const selectionKey = "sakti.workspace.conversation";
  let writes = 0;
  const app = await open("../../../App.tsx", {
    ...desktop,
    storage: { [selectionKey]: mission.mission_id },
    network: {
      ...network,
      [missionUrl]: { body: mission },
      [list]: () => ({ body: { items: writes ? [] : [first] } }),
      [post]: (req) => {
        writes++;
        const request: ResumeAll = JSON.parse(req.body!);
        return {
          body: {
            request_id: request.request_id,
            results: [{ ...target(1), outcome: "resumed", reason: null }],
          },
        };
      },
    },
  });
  await app.waitFor("Proposal approved");
  await app.waitUntil(() => app.enabled("Resume All"));
  // The renderer may reject the second activation because the first disables the button.
  await Promise.allSettled([app.press("Resume All"), app.press("Resume All")]);
  await app.waitFor("API setup · Recovery accepted");
  await app.waitFor("Workspace recovery · 0 eligible");
  expect(writes).toBe(1);
  expect(app.shows("Proposal approved")).toBe(true);
  expect(app.storage()[selectionKey]).toBe(mission.mission_id);
  app.dispose();
});

test("workspace recovery never silently truncates or saves an oversized batch", async () => {
  const many = Array.from({ length: 280 }, (_, index) => row(index + 1, "Setup " + index));
  const app = await open("../../../App.tsx", {
    ...desktop,
    network: { ...network, [list]: { body: { items: many } } },
  });
  await app.waitFor("Workspace recovery · 280 eligible");
  await app.waitUntil(() => app.enabled("Resume All"));
  await app.press("Resume All");
  await app.waitFor("The full recovery request exceeds the Host’s 32 KiB limit. Nothing was sent.");
  expect(app.shows("Retry same request")).toBe(false);
  expect(app.storage()[key] ?? "").toBe("");
  expect(app.requests().every((req) => req.method === "GET")).toBe(true);
  app.dispose();
});

test("workspace recovery distinguishes same-Mission siblings across seven roles and keeps a lost decision frozen", async () => {
  const scoped = (n: number, scope: RecoveryTarget["scope"]): RecoveryItem => ({
    ...row(n, "Release"),
    scope,
  });
  const original = [
    scoped(1, "onboarding"),
    scoped(2, "captain"),
    scoped(3, "leader"),
    scoped(4, "worker"),
    scoped(5, "worker"),
    scoped(6, "verify"),
    scoped(7, "subagent"),
    scoped(8, "assessment"),
  ];
  const excluded = { ...scoped(9, "worker"), state: "blocked", reason: "Stopped by user." };
  let visible = [...original].reverse();
  const bodies: string[] = [];
  const launch = (storage: Record<string, string>) =>
    open("../../../App.tsx", {
      ...desktop,
      storage,
      network: {
        ...network,
        [list]: () => ({ body: { items: [...visible, excluded] } }),
        [post]: (req) => {
          bodies.push(req.body!);
          const saved: ResumeAll = JSON.parse(req.body!);
          if (bodies.length === 1) {
            visible = [{ ...scoped(4, "worker"), attempt_id: id(99) }, scoped(10, "assessment")];
            return { error: "Response lost after admission" };
          }
          return {
            body: {
              request_id: saved.request_id,
              results: saved.items.map((v) => ({
                ...v,
                outcome:
                  v.scope === "verify" ? "stale" : v.scope === "assessment" ? "blocked" : "resumed",
                reason:
                  v.scope === "verify"
                    ? "New candidate."
                    : v.scope === "assessment"
                      ? "Parent ended."
                      : null,
              })),
            },
          };
        },
      },
    });
  const app = await launch({});
  await app.waitFor("Workspace recovery · 8 eligible");
  await app.waitFor("Subagent · Release · Eligible");
  await app.waitFor("Worker · Release · Blocked: Stopped by user.");
  await app.press("Resume All");
  await app.waitFor("Retry same request");
  expect(JSON.parse(bodies[0]).items).toEqual(
    original.map(({ scope, mission_id, attempt_id }) => ({ scope, mission_id, attempt_id })),
  );
  const saved = { ...app.storage() };
  app.dispose();
  const again = await launch(saved);
  await again.waitFor("Original request: 8 targets. New items are not included.");
  await again.waitFor("Original target: Worker · " + id(4));
  expect(bodies.length).toBe(1);
  await again.press("Retry same request");
  await again.waitFor("Verify · " + id(6) + " · Stale: New candidate.");
  await again.waitFor("Assessment · " + id(8) + " · Blocked: Parent ended.");
  expect(bodies[0]).toBe(bodies[1]);
  expect(again.shows("id:plan-message")).toBe(true);
  again.dispose();
});

// A dismissed recovery notice is local UI state. The next user message is an ordinary
// Mission turn: one chat request, no recovery request, and the accepted turn stays
// visible as the existing queue status while the Host establishes the session.
test("dismissing recovery keeps the Mission chat usable without a recovery request", async () => {
  const missionUrl = origin + "/v1/missions/" + mission.mission_id;
  const conversationUrl = missionUrl + "/conversation";
  const turnsPost = "POST " + missionUrl + "/turns";
  let current = { ...conversation, turns: [conversation.turns[0]] };
  const app = await open("../../../App.tsx", {
    ...desktop,
    storage: { "sakti.workspace.conversation": mission.mission_id },
    network: {
      ...network,
      [missionUrl]: { body: mission },
      [missionUrl + "/lifecycle"]: { status: 404, body: { code: "build_not_found" } },
      [conversationUrl]: () => ({ body: current }),
      [missionUrl + "/specification"]: { body: emptySpecification },
      [list]: { body: { items: [third] } },
      [turnsPost]: (req) => {
        const body = JSON.parse(req.body!);
        const accepted = {
          ...conversation.turns[1],
          turn_id: id(98),
          request_id: body.request_id,
          user_text: body.text,
          status: "queued" as const,
          assistant_text: "",
          selection: conversation.default_selection,
        };
        current = { ...current, turns: [...current.turns, accepted] };
        return { status: 202, body: accepted };
      },
    },
  });
  await app.waitFor("Proposal approved");
  await app.waitFor("Workspace recovery · 1 eligible");
  await app.press("id:workspace-recovery >> text:Dismiss");
  await app.waitFor("Show workspace recovery");
  expect(app.storage()[key] ?? "").toBe("");
  await app.waitFor("id:specify-message");
  await app.waitUntil(() => app.enabled("id:specify-message"));
  await app.type("id:specify-message", "continue");
  await app.submit("id:specify-message");
  await app.waitFor("Queued");
  expect(app.texts().filter((text) => text === "Queued").length).toBe(1);
  const writes = app.requests().filter((req) => req.method !== "GET");
  expect(writes.map((req) => req.method + " " + req.url)).toEqual([turnsPost]);
  const sent = JSON.parse(writes[0].body!);
  expect(sent.text).toBe("continue");
  expect(uuid(sent.request_id)).toBe(true);
  expect(app.requests().filter((req) => req.method === "POST").length).toBe(1);
  app.dispose();

  // Reload/reattach reads the accepted turn back from the Host without a new request.
  const reopened = await open("../../../App.tsx", {
    ...desktop,
    storage: { "sakti.workspace.conversation": mission.mission_id },
    network: {
      ...network,
      [missionUrl]: { body: mission },
      [missionUrl + "/lifecycle"]: { status: 404, body: { code: "build_not_found" } },
      [conversationUrl]: () => ({ body: current }),
      [missionUrl + "/specification"]: { body: emptySpecification },
      [list]: { body: { items: [third] } },
    },
  });
  await reopened.waitFor("continue");
  await reopened.waitFor("Queued");
  expect(reopened.texts().some((text) => text.includes("Specify is ready."))).toBe(true);
  expect(reopened.texts().filter((text) => text === "Queued").length).toBe(1);
  expect(reopened.requests().every((req) => req.method === "GET")).toBe(true);
  reopened.dispose();
});

const worker = { ...row(6, "Old"), scope: "worker" };
const invalidLists = {
  "duplicate known target": [worker, { ...worker, scope: "assessment" }],
  "duplicate unknown target": [worker, { ...worker, scope: "future_scope" }],
  "unexpected reason": [{ ...worker, reason: "Not eligible" }],
  "missing blocker reason": [{ ...worker, state: "blocked", reason: null }],
  "invalid attempt ID": [{ ...worker, attempt_id: "not-a-uuid" }],
};

for (const [description, rows] of Object.entries(invalidLists)) {
  test(`workspace recovery rejects a discovery list with a ${description}`, async () => {
    let current: unknown[] = [worker];
    const app = await open("../../../App.tsx", {
      ...desktop,
      network: { ...network, [list]: () => ({ body: { items: current } }) },
    });
    await app.waitFor("Worker · Old · Eligible");
    current = rows;
    await app.wait(5100);
    await app.waitFor("Showing the last confirmed list.");
    expect(app.enabled("Resume All")).toBe(false);
    expect(app.requests().every((req) => req.method === "GET")).toBe(true);
    app.dispose();
  });
}
