import { expect, open, test } from "nsh/test";
import draft from "~/fixtures/protocol/mission/proposal.json";
import proposals from "~/fixtures/protocol/mission/proposals.json";
import result from "~/fixtures/protocol/mission/approval.json";
import approval from "~/fixtures/protocol/mission/approve.json";
import changed from "~/fixtures/protocol/mission/base-changed.json";
import failed from "~/fixtures/protocol/mission/leader-failed.json";
import interrupted from "~/fixtures/protocol/mission/leader-interrupted.json";
import rejected from "~/fixtures/protocol/mission/error-leader_attempt_conflict.json";
import catalog from "~/fixtures/protocol/agent/catalog.json";
import prefs from "~/fixtures/protocol/agent/preferences.json";
import { conflict, input, mission, proposal, selection } from "../wire";

const entry = "../testing/test-entry.tsx",
  host = "http://127.0.0.1:47735/v1";
const list = host + "/mission-proposals?origin_request_id=" + draft.origin_request_id + "&limit=50";
const proposalURL = host + "/mission-proposals/" + draft.proposal_id,
  approve = "POST " + proposalURL + "/approval";
const missionURL = host + "/missions/" + result.mission.mission_id,
  retry = "POST " + missionURL + "/leader-retries";
const base = {
  [list]: { body: proposals },
  [host + "/agents"]: { body: catalog },
  [host + "/agent-preferences"]: { body: prefs },
};
const desktop = { width: 1000, height: 2800, clock: {}, platform: "macos" as const };
const approveButton = "Approve revision 1",
  label = "Leader: mistral-vibe · runtime default model · no profile";

test("rejects malformed nested data, inconsistent states, invalid UUIDs and byte bounds", () => {
  expect(proposal(draft)).toBe(true);
  expect(mission(result.mission)).toBe(true);
  expect(conflict(changed)).toBe(true);
  expect(proposal({ ...draft, leader_selection: undefined })).toBe(false);
  expect(proposal({ ...draft, revision: -1 })).toBe(false);
  expect(
    proposal({ ...draft, proposal_id: draft.proposal_id.toUpperCase().replace("0000", "ABCD") }),
  ).toBe(false);
  expect(proposal({ ...draft, status: "approved" })).toBe(false);
  expect(proposal({ ...draft, projects: [draft.projects[0], draft.projects[0]] })).toBe(false);
  expect(
    proposal({
      ...draft,
      projects: [{ ...draft.projects[0], base_branch: "refs/heads/foo..bar" }],
    }),
  ).toBe(false);
  expect(proposal({ ...draft, brief: { ...draft.brief, title: "é".repeat(65) } })).toBe(false);
  expect(
    input({ ...draft, brief: { ...draft.brief, constraints: Array(17).fill("x".repeat(2048)) } }),
  ).toBe(false);
  expect(
    mission({ ...failed, leader_attempt: { ...failed.leader_attempt, status: "running" } }),
  ).toBe(false);
  expect(mission({ ...failed, phase: "build" })).toBe(false);
  expect(selection({ ...approval.leader_selection, profile_id: undefined })).toBe(false);
  expect(
    conflict({
      ...changed,
      changed_projects: [{ ...changed.changed_projects[0], expected_commit: "f".repeat(40) }],
    }),
  ).toBe(false);
});

test("reviews both refs and exact selection, then recovers lost approval with an identical body", async () => {
  const writes: string[] = [];
  const app = await open(entry, {
    ...desktop,
    network: {
      ...base,
      [approve]: (req) => {
        writes.push(req.body!);
        return writes.length === 1 ? { error: "response lost" } : { status: 200, body: result };
      },
      [missionURL]: { body: failed },
    },
  });
  await app.waitFor(label);
  for (const p of draft.projects) {
    expect(app.texts()).toContain(p.name);
    expect(app.texts()).toContain(p.base_commit);
  }
  expect(writes.length).toBe(0);
  await app.press(approveButton);
  await app.waitFor("Retry same request");
  expect(app.enabled(approveButton)).toBe(false);
  await app.press("Retry same request");
  await app.waitFor("Leader turn: failed");
  expect(writes.length).toBe(2);
  expect(writes[0]).toBe(writes[1]);
  expect(JSON.parse(writes[0])).toEqual(approval);
  expect(app.texts()).toContain("Conversation: " + failed.conversation_id);
});

test("reload after lost approval opens the recorded Mission without another POST", async () => {
  const app = await open(entry, {
    ...desktop,
    network: {
      ...base,
      [approve]: { error: "response lost" },
      [proposalURL]: { body: result.proposal },
      [missionURL]: { body: failed },
    },
  });
  await app.waitFor(label);
  await app.press(approveButton);
  await app.waitFor("Retry same request");
  await app.press("Reload proposal");
  await app.waitFor("Open Mission");
  await app.press("Open Mission");
  await app.waitFor("Leader turn: failed");
  expect(app.requests().filter((r) => r.method === "POST").length).toBe(1);
});

test("multiple supported choices do not invent a default; only manual fixture selection enables approval", async () => {
  const app = await open(entry, {
    ...desktop,
    network: {
      ...base,
      [host + "/agents"]: {
        body: { agents: [...catalog.agents, { ...catalog.agents[0], agent_id: "fixture-two" }] },
      },
    },
  });
  await app.waitFor("Leader: No Leader selected");
  expect(app.enabled(approveButton)).toBe(false);
  await app.press("Select fixture Leader");
  await app.waitFor(label);
  expect(app.enabled(approveButton)).toBe(true);
  await app.press("Use default Leader");
  await app.waitFor("Leader: No Leader selected");
  expect(app.requests().filter((r) => r.method !== "GET").length).toBe(0);
});

test("stale revisions preserve unsaved edits and require explicit review before reusing them", async () => {
  const current = { ...draft, revision: 2 },
    writes: string[] = [];
  const app = await open(entry, {
    ...desktop,
    network: {
      ...base,
      ["PUT " + proposalURL]: (req) => {
        writes.push(req.body!);
        if (writes.length === 1)
          return {
            status: 409,
            body: { code: "stale_revision", proposal: current, changed_projects: [] },
          };
        return {
          body: { ...current, revision: 3, brief: { ...current.brief, title: "Keep this draft" } },
        };
      },
    },
  });
  await app.waitFor(label);
  await app.press("Revise proposal");
  await app.clear("label:Mission title");
  await app.type("label:Mission title", "Keep this draft");
  await app.submit("label:Mission title");
  await app.waitFor("Keep edits against revision 2");
  expect(app.enabled("Save revision")).toBe(false);
  await app.press("Keep edits against revision 2");
  await app.press("Save revision");
  await app.waitFor("Approve revision 3");
  expect(writes.map((w) => JSON.parse(w).expected_revision)).toEqual([1, 2]);
  expect(writes.map((w) => JSON.parse(w).input.brief.title)).toEqual([
    "Keep this draft",
    "Keep this draft",
  ]);
  expect(app.requests().filter((r) => r.method === "POST").length).toBe(0);
});

test("removed base shows both identities and blocks re-approval until a new revision is resolved", async () => {
  const item = { ...changed.changed_projects[0], current_commit: null };
  const app = await open(entry, {
    ...desktop,
    network: {
      ...base,
      [approve]: { status: 409, body: { ...changed, changed_projects: [item] } },
      ["PUT " + proposalURL]: { body: { ...draft, revision: 2 } },
    },
  });
  await app.waitFor(label);
  await app.press(approveButton);
  await app.waitFor(
    "Base changed. Save a revision to resolve the refs again.\n" +
      item.project_id +
      ": " +
      item.expected_commit +
      " → ref removed",
  );
  expect(app.enabled(approveButton)).toBe(false);
  await app.press("Revise proposal");
  await app.press("Save revision");
  await app.waitFor("Approve revision 2");
  expect(app.enabled("Approve revision 2")).toBe(true);
});

test("unknown rejection and a malformed approval do not create a local Mission", async () => {
  let first = true;
  const app = await open(entry, {
    ...desktop,
    network: {
      ...base,
      [approve]: () => {
        if (first) {
          first = false;
          return { status: 422, body: { code: "unknown-secret-text" } };
        }
        return {
          status: 201,
          body: { ...result, mission: { ...result.mission, conversation_id: null } },
        };
      },
    },
  });
  await app.waitFor(label);
  await app.press(approveButton);
  await app.waitFor("Retry same request");
  await app.press("Retry same request");
  await app.waitFor("Retry same request");
  expect(app.texts().includes("Mission · Specify")).toBe(false);
  expect(app.texts().some((t) => t.includes("unknown-secret-text"))).toBe(false);
  expect(app.requests().filter((r) => r.url === missionURL).length).toBe(0);
});

test("two Project references open one conversation; Back preserves the composer draft", async () => {
  const app = await open(entry, {
    ...desktop,
    network: { ...base, [missionURL]: { body: interrupted } },
  });
  await app.type("id:plan-message", "Still unsent");
  await app.press("Open from API");
  await app.waitFor("Conversation: " + interrupted.conversation_id);
  await app.waitFor("Partial findings.");
  await app.press("Back to Plan");
  await app.waitFor("Still unsent");
  await app.press("Open from Desktop");
  await app.waitFor("Conversation: " + interrupted.conversation_id);
  await app.waitFor("Leader turn: interrupted");
  expect(app.requests().filter((r) => r.url === missionURL).length).toBe(2);
  expect(app.requests().filter((r) => r.method === "POST").length).toBe(0);
});

test("keyboard Tab and return open an existing Mission without approving or starting a retry", async () => {
  const app = await open(entry, {
    ...desktop,
    network: { ...base, [missionURL]: { body: interrupted } },
  });
  await app.waitFor("Open from API");
  await app.keyboard.press("tab"); // Plan input
  await app.keyboard.press("tab"); // first repository reference
  await app.keyboard.press("enter");
  await app.waitFor("Leader turn: interrupted");
  expect(app.requests().filter((r) => r.method !== "GET").length).toBe(0);
});

test("explicit retry keeps the Mission and reuses its operation ID after an ambiguous response", async () => {
  const writes: string[] = [],
    newId = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
  const next = {
    ...failed,
    leader_attempt: {
      ...failed.leader_attempt,
      attempt_id: newId,
      status: "completed",
      error_code: null,
      assistant_text: "Specify ready.",
    },
  };
  const app = await open(entry, {
    ...desktop,
    network: {
      ...base,
      [missionURL]: { body: failed },
      [retry]: (req) => {
        writes.push(req.body!);
        return writes.length === 1 ? { error: "lost" } : { status: 200, body: next };
      },
    },
  });
  await app.press("Open from Desktop");
  await app.waitFor("Leader turn: failed");
  await app.press("Retry Leader turn");
  await app.waitFor("Resend same retry");
  await app.press("Resend same retry");
  await app.waitFor("Specify ready.");
  expect(writes.length).toBe(2);
  expect(writes[1]).toBe(writes[0]);
  expect(JSON.parse(writes[0]).expected_attempt_id).toBe(failed.leader_attempt.attempt_id);
  expect(app.texts()).toContain("Conversation: " + failed.conversation_id);
});

test("durable retry conflict remains visible; disposing the Mission stops queued polls", async () => {
  let reads = 0;
  const app = await open(entry, {
    ...desktop,
    network: {
      ...base,
      [missionURL]: () => ({ body: ++reads === 1 ? failed : result.mission }),
      [retry]: { status: 409, body: rejected },
    },
  });
  await app.press("Open from Desktop");
  await app.waitFor("Leader turn: failed");
  await app.press("Retry Leader turn");
  await app.waitFor("Retry rejected: leader_attempt_conflict. Reload the current attempt.");
  await app.press("Reload Mission");
  await app.waitFor("Leader turn: queued");
  await app.press("Back to Plan");
  await app.wait(1600);
  expect(reads).toBe(2);
});

test("malformed attempt response cannot displace the last verified Mission", async () => {
  let first = true;
  const app = await open(entry, {
    ...desktop,
    network: {
      ...base,
      [missionURL]: () => {
        if (first) {
          first = false;
          return { body: interrupted };
        }
        return {
          body: {
            ...interrupted,
            leader_attempt: { ...interrupted.leader_attempt, error_code: "made_up" },
          },
        };
      },
    },
  });
  await app.press("Open from Desktop");
  await app.waitFor("Partial findings.");
  await app.press("Reload Mission");
  await app.waitFor("Invalid or unavailable Mission response. Reload to try again.");
  expect(app.texts()).toContain("Partial findings.");
  expect(app.texts()).toContain("Leader turn: interrupted");
});

test("pending approval disables writes; leaving the proposal aborts late navigation", async () => {
  const app = await open(entry, {
    ...desktop,
    network: {
      ...base,
      [approve]: { status: 201, body: result, open: true },
      [missionURL]: { body: interrupted },
    },
  });
  await app.waitFor(label);
  await app.press(approveButton);
  expect(app.enabled(approveButton)).toBe(false);
  expect(app.enabled("Revise proposal")).toBe(false);
  await app.press("Open from Desktop");
  await app.waitFor("Partial findings.");
  await app.press("Back to Plan");
  await app.wait(5100);
  await app.waitFor(approveButton);
  expect(app.requests().filter((r) => r.method === "POST").length).toBe(1);
  expect(app.requests().filter((r) => r.url === missionURL).length).toBe(1);
});

test("evidence and continued pages stay reviewable; a foreign-origin page is never appended", async () => {
  const cursor = "next/2";
  const evidence = {
    ...draft,
    brief: { ...draft.brief, exploration_ids: [failed.conversation_id] },
  };
  const foreign = {
    ...draft,
    proposal_id: failed.mission_id,
    origin_request_id: failed.conversation_id,
    brief: { ...draft.brief, title: "Wrong turn" },
  };
  const app = await open(entry, {
    ...desktop,
    network: {
      ...base,
      [list]: { body: { proposals: [evidence], next_cursor: cursor } },
      [list + "&after=next%2F2"]: { body: { proposals: [foreign], next_cursor: null } },
    },
  });
  await app.waitFor("More proposals");
  await app.waitFor(failed.conversation_id);
  await app.press("More proposals");
  await app.waitFor("Invalid or unavailable Host response");
  expect(app.texts().includes("Wrong turn")).toBe(false);
  expect(app.texts()).toContain("More proposals");
});
