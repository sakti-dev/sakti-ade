import { expect, open, test, type App } from "nsh/test";
import accepted from "~/fixtures/protocol/mission/approval.json";
import running from "~/fixtures/protocol/specify/conversation.json";
import original from "~/fixtures/protocol/specify/specification.json";
import empty from "~/fixtures/protocol/specify/spec-empty.json";
import interrupted from "~/fixtures/protocol/specify/turn-interrupted.json";
import stopped from "~/fixtures/protocol/specify/turn-cancelled.json";
import { isContent, isConversation, isRevision, isScope, isSpecification, isTurn } from "../wire";
import { isSubmission } from "../../orchestration/wire";
import { orchestrationFixture } from "../../orchestration/testing/fixture";

const entry = "../testing/FixtureApp.tsx";
const desktop = {
  width: 1100,
  height: 2600,
  platform: "linux" as const,
  reducedMotion: true,
  clock: {},
};
const label = "label:",
  bodyLabel = label + "Shared Markdown",
  messageLabel = label + "Message Specify";
function writes(app: App): string[] {
  return JSON.parse(
    app
      .texts()
      .find((t) => t.startsWith("Writes: "))!
      .slice(8),
  );
}
function payload(line: string) {
  return JSON.parse(line.slice(line.indexOf("{")));
}
async function start(app: App) {
  await app.press("Open Mission");
  await app.waitFor("id:mission-transcript");
}
async function editor(app: App) {
  await app.press("Open specification");
  await app.waitFor("No specification yet.");
  await app.press("Write specification");
  await app.waitFor("Editing from revision 0");
}
// The plan arrives on the next conversation read, so reopen the Mission the way a
// returning reader does.
async function plan(app: App, button = "Fixture: orchestration plan") {
  await app.press(button);
  await app.press("Back to Missions");
  await app.press("Open Mission");
  await app.waitFor("Orchestration plan");
}
test("shows permission requested by the kickoff attempt when the chat opens", async () => {
  const app = await open(entry, desktop);
  await app.press("Fixture: kickoff approval");
  await start(app);
  await app.waitFor("Permission requested");
  expect(app.shows("git status --short")).toBe(true);
  await app.press("Approve once");
  await app.waitUntil(() => !app.shows("Permission requested"));
  expect(writes(app)).toEqual([
    'POST /v1/codemode/approvals/kickoff-bash {"decision":"approve_once"}',
  ]);
});
test("reopening a Mission shows the completed turn after an interrupted kickoff", async () => {
  const app = await open(entry, desktop);
  await start(app);
  await app.press("Back to Missions");
  await app.press("Fixture: completed turn with Bash");
  await start(app);
  await app.waitFor("The latest turn staged the specification.");
  expect(app.shows("Interrupted")).toBe(true);
});
for (const phase of ["Specify", "Build"]) {
  test("shows permission requested by a Leader follow-up in " + phase, async () => {
    const app = await open(entry, desktop);
    if (phase === "Build") await app.press("Fixture: read-only");
    await app.press("Fixture: follow-up approval");
    await start(app);
    await app.waitFor("Permission requested");
    expect(app.shows("Approve once")).toBe(true);
  });
}
test("validates frozen identities, one initial turn, state, explicit nulls, scope and serialized byte bounds", () => {
  const m = accepted.mission;
  if (!isScope(m, running.mission_id)) throw new Error("bad scope");
  expect(isScope({ ...m, phase: "build" }, running.mission_id)).toBe(true);
  expect(isConversation(running, m) && isTurn(interrupted) && isTurn(stopped)).toBe(true);
  expect(isConversation({ ...running, can_message_leader: "true" }, m)).toBe(false);
  expect(isConversation({ ...running, can_message_leader: null }, m)).toBe(false);
  expect(isConversation({ ...running, can_message_leader: undefined }, m)).toBe(true);
  expect(isSpecification(empty, m) && isSpecification(original, m)).toBe(true);
  expect(isTurn({ ...stopped, error_code: null })).toBe(false);
  expect(
    isConversation(
      {
        ...running,
        turns: [
          {
            ...running.turns[0],
            status: stopped.status,
            error_code: stopped.error_code,
          },
        ],
        default_selection: running.turns[0].selection,
      },
      m,
    ),
  ).toBe(true);
  expect(isTurn({ ...interrupted, assistant_text: "界".repeat(11000) })).toBe(false);
  expect(isConversation({ ...running, turns: [running.turns[0], running.turns[0]] }, m)).toBe(
    false,
  );
  expect(isConversation({ ...running, conversation_id: m.mission_id }, m)).toBe(false);
  expect(
    isConversation(
      {
        ...running,
        default_selection: { ...running.default_selection, profile_id: running.mission_id },
      },
      m,
    ),
  ).toBe(false);
  expect(isSpecification({ ...empty, approved_revision: 1 }, m)).toBe(false);
  expect(isSpecification({ ...original, approved_revision: 2 }, m)).toBe(false);
  expect(isRevision({ ...original.current, source_turn_id: undefined }, m)).toBe(false);
  expect(
    isContent({ markdown: "x", projects: [{ project_id: m.mission_id, markdown: "x" }] }, m),
  ).toBe(false);
  expect(isContent({ markdown: "界".repeat(16385), projects: [] }, m)).toBe(false);
  expect(isContent({ markdown: "\\".repeat(32768), projects: [] }, m)).toBe(false);
  expect(
    isContent(
      {
        markdown: "x",
        projects: m.projects.map((p) => ({
          project_id: p.project_id,
          markdown: "界".repeat(5462),
        })),
      },
      m,
    ),
  ).toBe(false);
});

test("accepts the three preview modes and rejects a plan the Client cannot draw", () => {
  const plan = orchestrationFixture(3, running.turns[1].turn_id);
  expect(isSubmission(plan)).toBe(true);
  expect(isSubmission({ ...plan, approved_mode: null })).toBe(true);
  expect(isSubmission({ ...plan, approved_mode: "dag" })).toBe(true);
  expect(isSubmission({ ...plan, approved_mode: "parallel" })).toBe(false);
  expect(isSubmission({ ...plan, submission_id: "3" })).toBe(false);
  expect(isSubmission({ ...plan, revision: 0 })).toBe(false);
  expect(isSubmission({ ...plan, source_turn_id: null })).toBe(false);
  expect(
    isSubmission({
      ...plan,
      modes: { ...plan.modes, seq: { builder: plan.modes.seq.builder, steps: [] } },
    }),
  ).toBe(false);
  expect(
    isSubmission({
      ...plan,
      modes: {
        ...plan.modes,
        dag: {
          steps: plan.modes.dag!.steps.map((step) =>
            step.id === "api" ? { ...step, depends_on: ["tests"] } : step,
          ),
        },
      },
    }),
  ).toBe(false);
  expect(
    isSubmission({
      ...plan,
      modes: {
        ...plan.modes,
        dag: {
          steps: plan.modes.dag!.steps.map((step) =>
            step.id === "ui" ? { ...step, depends_on: ["ghost"] } : step,
          ),
        },
      },
    }),
  ).toBe(false);
  expect(
    isSubmission({
      ...plan,
      modes: {
        ...plan.modes,
        max: {
          steps: plan.modes.max!.steps.map((step) =>
            step.id === "verify" ? { ...step, depends_on: ["api"] } : step,
          ),
        },
      },
    }),
  ).toBe(false);
  expect(
    isSubmission({
      ...plan,
      modes: { seq: plan.modes.seq },
    }),
  ).toBe(false);
  expect(
    isSubmission({
      ...plan,
      modes: {
        seq: plan.modes.seq,
        omitted_reasons: {
          dag: "Single-file sequential change.",
          max: "No shared contract or fan-out.",
        },
      },
    }),
  ).toBe(true);
});

test("an unavailable Max Parallel check is shown before approval", async () => {
  const app = await open(entry, desktop);
  await start(app);
  await plan(app, "Fixture: blocked Max Parallel");
  await app.press("label:Orchestration mode");
  await app.press("role:option[Max Parallel · Contract-First]");
  await app.waitFor(
    "The Contract Freeze script is unavailable at the Mission base. Ask the Leader to update the specification and submit the plan again.",
  );
  expect(writes(app)).toEqual([]);
  await app.press("label:Orchestration mode");
  await app.press("role:option[Parallel · DAG]");
  await app.press("Approve & Start Build");
  await app.waitFor("Orchestration approved");
  expect(writes(app).length).toBe(1);
});

test("the plan opens the exact captured verification script", async () => {
  const app = await open(entry, desktop);
  await start(app);
  await plan(app, "Fixture: reviewed verification script");
  await app.waitFor("label:Verification check / scripts/check.sh");
  await app.press("label:Verification check / scripts/check.sh");
  await app.waitFor("test -f src/contract.ts");
  expect(writes(app)).toEqual([]);
});

test("the orchestration plan follows its turn and approves exactly the shown mode", async () => {
  const app = await open(entry, desktop);
  await start(app);
  await plan(app);
  expect(app.texts()).toContain("Revision 1");
  expect(app.shows("label:Builder")).toBe(true);
  expect(app.shows("label:Verify CSV export")).toBe(true);
  expect(app.texts()).toContain("3 steps · 1 session");
  expect(app.texts()).toContain("Pi · deepseek-v4.1");
  await app.hover("label:Builder");
  await app.waitFor("1. Build the CSV export endpoint");
  expect(app.texts()).toContain("Runs the checklist in one fresh Build session.");
  await app.hover("label:Verify CSV export");
  await app.waitFor("Waits for Builder.");
  await app.press("label:Orchestration mode");
  await app.press("role:option[Max Parallel · Contract-First]");
  await app.waitFor("Contract Freeze");
  expect(app.shows("label:CSV endpoint")).toBe(true);
  expect(app.shows("label:End-to-end tests")).toBe(true);
  expect(writes(app)).toEqual([]);
  await app.press("Approve & Start Build");
  await app.waitFor("Orchestration approved");
  expect(app.texts()).toContain("Orchestration mode · Max Parallel · Contract-First");
  expect(app.shows("Approve & Start Build")).toBe(false);
  const ops = writes(app);
  // One click: the reviewed revision and the Build are authorized together.
  expect(ops.length).toBe(1);
  expect(ops[0].startsWith("POST /v1/missions/" + running.mission_id + "/build")).toBe(true);
  expect(payload(ops[0])).toMatchObject({
    specification_revision: 1,
    submission_id: "77777777-7777-4777-8777-777777777777",
    mode: "max",
  });
  expect(payload(ops[0]).projects.length).toBe(2);
});

test("a plan for a replaced revision keeps its preview but withholds approval", async () => {
  const app = await open(entry, desktop);
  await start(app);
  await plan(app, "Fixture: stale plan");
  await app.waitFor("The specification changed after this plan. Ask the Leader for a new plan.");
  expect(app.shows("Approve & Start Build")).toBe(false);
  expect(app.shows("label:Builder")).toBe(true);
  expect(app.texts()).toContain("Revision 2");
});

test("an authorized Build shows the recorded mode after a remount", async () => {
  const app = await open(entry, desktop);
  await app.press("Fixture: read-only");
  await app.press("Fixture: orchestration plan");
  await start(app);
  await app.waitFor("Orchestration approved");
  expect(app.texts()).toContain("Orchestration mode · Parallel · DAG");
  expect(app.shows("label:Orchestration mode")).toBe(false);
  expect(app.shows("Approve & Start Build")).toBe(false);
  expect(app.shows("label:CSV endpoint")).toBe(true);
  expect(app.shows("label:Download button")).toBe(true);
  expect(app.texts()).toContain("This plan is approved for Build.");
  expect(writes(app)).toEqual([]);
});

for (const colorScheme of ["light", "dark"] as const) {
  test(
    "keyboard opens Specify; editing does not approve; approval is exact (" + colorScheme + ")",
    async () => {
      const app = await open(entry, { ...desktop, colorScheme });
      await app.waitFor("Open Mission");
      await app.keyboard.press("tab");
      await app.keyboard.press("enter");
      await app.waitFor("id:mission-transcript");
      await editor(app);
      await app.type(bodyLabel, "# Shared scope");
      await app.press("Add appendix: Desktop");
      await app.type(label + "Desktop appendix", "Desktop only");
      await app.press("Save specification");
      await app.waitFor("Saved revision 1.");
      expect(writes(app).length).toBe(1);
      expect(writes(app)[0].startsWith("PUT ")).toBe(true);
      expect(payload(writes(app)[0]).content).toEqual({
        markdown: "# Shared scope",
        projects: [
          { project_id: accepted.mission.projects[1].project_id, markdown: "Desktop only" },
        ],
      });
      await app.press("Approve specification revision 1");
      await app.waitFor("Approved · revision 1");
      expect(writes(app).length).toBe(2);
      expect(payload(writes(app)[1]).revision).toBe(1);
      await app.press("Edit specification");
      await app.clear(bodyLabel);
      await app.type(bodyLabel, "# Revised");
      await app.press("Save specification");
      await app.waitFor("Approval outdated · revision 1 approved; current is 2");
      await app.press("Previous revision");
      await app.waitFor("# Shared scope");
      expect(app.texts().includes("Approve specification revision 2")).toBe(false);
      await app.press("Return to current revision 2");
      await app.waitFor("# Revised");
      expect(writes(app).length).toBe(3);
    },
  );
}

test("loading, network error and retry preserve the last verified partial reply", async () => {
  const app = await open(entry, desktop);
  await app.press("Fixture: pause reads");
  await app.press("Fixture: running");
  await app.press("Open Mission");
  await app.waitFor("Loading Specify…");
  await app.press("Fixture: resume reads");
  await app.waitFor("The shared contract");
  await app.press("Fixture: invalid response");
  await app.waitFor("Could not sync Specify. Retrying…");
  expect(app.texts()).toContain("The shared contract");
  await app.press("Fixture: invalid response");
  await app.press("Fixture: fail");
  await app.waitFor("The runtime stopped before it finished. The message was not resent.");
  expect(writes(app).length).toBe(0);
});

test("closing while streaming only stops observation; interrupted text survives Back and re-open", async () => {
  const app = await open(entry, desktop);
  await app.press("Fixture: running");
  await start(app);
  await app.waitFor("The shared contract");
  expect(app.enabled("id:composer-send")).toBe(true);
  await app.press("Back to Missions");
  await app.press("Fixture: interrupt");
  await app.wait(1600);
  await start(app);
  await app.waitFor("The Host stopped before the turn finished. Partial text was kept.");
  expect(app.texts()).toContain("The shared contract");
  expect(app.texts().filter((t) => t === running.turns[0].user_text).length).toBe(1);
  await app.press("Copy last message to composer");
  expect(app.value(messageLabel)).toBe(interrupted.user_text);
  expect(writes(app).length).toBe(0);
});

test("the Specify composer stays at the bottom of the transcript", async () => {
  const app = await open(entry, { ...desktop, height: 900 });
  await start(app);
  const transcript = "id:mission-transcript";
  const composer = "id:mission-composer-dock";
  await app.waitFor(composer);
  await app.waitFor("Proposal approved");
  const list = app.layout(transcript)!;
  const dock = app.layout(composer)!;
  expect(Math.abs(list.y + list.height - dock.y - dock.height)).toBeLessThan(2);
  expect(app.shows("Approved objective")).toBe(false);
  expect(app.texts().some((line) => line.startsWith("Next message:"))).toBe(false);
  await app.type(messageLabel, "Keep the audit log");
  expect(app.layout(composer)?.y).toBe(dock.y);
  expect(app.value(messageLabel)).toBe("Keep the audit log");
  expect(writes(app)).toEqual([]);
});
test("explicit cancellation targets the displayed active turn without clearing committed text", async () => {
  const app = await open(entry, desktop);
  await app.press("Fixture: running");
  await start(app);
  await app.waitFor("label:Stop Specify");
  await app.press("label:Stop Specify");
  await app.waitFor("You cancelled this turn. Partial text was kept.");
  expect(app.texts()).toContain("The shared contract");
  expect(writes(app).length).toBe(1);
  expect(payload(writes(app)[0]).expected_turn_id).toBe(running.turns[1].turn_id);
});

test("Steer queues a follow-up until the running turn finishes", async () => {
  const app = await open(entry, desktop);
  await app.press("Fixture: running");
  await start(app);
  await app.type(messageLabel, "Preserve the existing schema");
  await app.press("label:Steer Specify");
  await app.waitFor("Follow-up queued");
  expect(writes(app)).toEqual([]);
  await app.press("Fixture: finish");
  await app.wait(1600);
  await app.waitFor("Preserve the existing schema");
  expect(writes(app).length).toBe(1);
  expect(payload(writes(app)[0]).text).toBe("Preserve the existing schema");
  expect(app.shows("Follow-up queued")).toBe(false);
});
test("retries an uncertain send using the exact same identity, text and null selection", async () => {
  const app = await open(entry, desktop);
  await start(app);
  await app.type(messageLabel, "  Exact text  ");
  await app.press("Fixture: lose response");
  await app.submit(messageLabel);
  await app.waitFor("Retry same request");
  expect(app.enabled("id:composer-send")).toBe(false);
  await app.press("Retry same request");
  await app.waitFor("label:Stop Specify");
  const ops = writes(app);
  expect(ops.length).toBe(2);
  expect(ops[0]).toBe(ops[1]);
  expect(payload(ops[0]).text).toBe("  Exact text  ");
  expect(payload(ops[0]).selection).toBe(null);
  expect(app.texts().filter((t) => t === "  Exact text  ").length).toBe(1);
});
test("concurrent draft survives conflict; sync never implicitly rebases, saves or approves it", async () => {
  const app = await open(entry, desktop);
  await start(app);
  await editor(app);
  await app.type(bodyLabel, "My unsaved Markdown");
  await app.press("Fixture: concurrent edit");
  await app.press("Save specification");
  await app.waitFor("Reapply edits to revision 1");
  expect(app.value(bodyLabel)).toBe("My unsaved Markdown");
  await app.wait(5100);
  expect(app.enabled("Save specification")).toBe(false);
  await app.press("Reapply edits to revision 1");
  await app.press("Save specification");
  await app.waitFor("Saved revision 2.");
  expect(writes(app).map((w) => payload(w).expected_revision)).toEqual([0, 1]);
  expect(writes(app).map((w) => payload(w).content.markdown)).toEqual([
    "My unsaved Markdown",
    "My unsaved Markdown",
  ]);
  expect(app.texts()).toContain("Not approved");
});
test("Build phase keeps history and hides the composer and editor", async () => {
  const app = await open(entry, desktop);
  await app.press("Fixture: read-only");
  await start(app);
  await app.waitFor("Read-only · Specify changes are unavailable.");
  expect(app.shows("id:composer-send")).toBe(false);
  await app.press("Open specification");
  await app.waitFor("No specification yet.");
  expect(app.texts().includes("Write specification")).toBe(false);
  expect(writes(app).length).toBe(0);
});
test("an explicit picker choice is sent as an immutable snapshot rather than creating a profile", async () => {
  const app = await open(entry, desktop);
  await start(app);
  expect(app.shows("label:Attach a file")).toBe(true);
  expect(app.shows("label:Voice input")).toBe(true);
  await app.press("label:Permissions");
  await app.waitFor("label:Ask for approval");
  await app.keyboard.press("escape");
  await app.press("label:Projects");
  await app.waitFor("Mission Projects");
  expect(app.shows("Choose Projects")).toBe(false);
  await app.keyboard.press("escape");
  await app.press("label:Model and runtime: Mistral Vibe");
  await app.waitFor("label:Search models");
  await app.press("role:option[Runtime default model]");
  await app.waitFor("Reset model");
  expect(app.enabled("Reset model")).toBe(true);
  await app.keyboard.press("escape");
  await app.type(messageLabel, "Use this configuration");
  await app.press("id:composer-send");
  await app.waitFor("label:Stop Specify");
  const ops = writes(app);
  expect(ops.length).toBe(1);
  expect(payload(ops[0]).selection).toEqual(accepted.mission.leader_selection);
  expect(ops.some((w) => w.startsWith("POST /v1/agent-profiles"))).toBe(false);
});
