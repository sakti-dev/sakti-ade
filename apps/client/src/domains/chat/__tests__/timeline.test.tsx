import { expect, open, test } from "nsh/test";
import type { ChatToolActivity, ExploreRun } from "~/contracts/chat";
import { decodeFrame, pendingApprovalIds, type StreamFrame } from "../stream-wire";
import { resolveActivityIcon } from "../parts/activity-icons";
import { isChatActivity } from "../activity-wire";
import { subagentTurns } from "../subagent-transcript";
import { projectTimeline, summarizeWork } from "../timeline";

type Event = StreamFrame["event"];

function frames(events: Event[]): StreamFrame[] {
  return events.map((event, index) => ({
    scope: "plan",
    id: "captain",
    turn_id: "turn",
    seq: index + 1,
    ts_ms: 1000 + index,
    event,
  }));
}

function tool(
  ordinal: number,
  kind: ChatToolActivity["kind"],
  path: string | null = null,
): ChatToolActivity {
  return { ordinal, kind, path, status: "running" };
}

test("tool icons distinguish actions that share a timeline kind", () => {
  const reads = ["read", "ls", "codedb_read", "git_show"];
  const writes = ["write", "move", "rm"];
  expect(new Set(reads.map((name) => resolveActivityIcon(name, "read")[1])).size).toBe(4);
  expect(new Set(writes.map((name) => resolveActivityIcon(name, "write")[1])).size).toBe(3);
  expect(resolveActivityIcon("git_show", "read")[0]).toBe("activity-git");
});

test("tool icons resolve aliases, unnamed actions and unknown provider tools", () => {
  expect(resolveActivityIcon("delegate_subagent")).toBe(resolveActivityIcon("subagent"));
  expect(resolveActivityIcon("verify.commit")).toBe(resolveActivityIcon("git_show"));
  expect(resolveActivityIcon("verify.diff")).toBe(resolveActivityIcon("git_diff"));
  expect(resolveActivityIcon(null, "command")).toBe(resolveActivityIcon("bash"));
  expect(resolveActivityIcon("provider_custom", "read")).toBe(resolveActivityIcon());
  expect(resolveActivityIcon("constructor")).toBe(resolveActivityIcon());
});

test("index preparation stays visible across replay and clears on ready or failure", () => {
  const pending: Event[] = [{ type: "turn_started" }, { type: "index_preparing" }];
  expect(projectTimeline(frames(pending), true).indexing).toBe(true);
  expect(projectTimeline(frames([...pending, { type: "index_ready" }]), true).indexing).toBe(false);
  expect(
    projectTimeline(frames([...pending, { type: "turn_finished", status: "failed" }]), false)
      .indexing,
  ).toBe(false);
});

test("retry progress survives replay and clears when the turn settles", () => {
  const retry = {
    type: "retry_waiting",
    owner: "provider",
    attempt: 1,
    limit: 3,
    delay_ms: 3000,
  } as const;
  const events: Event[] = [{ type: "turn_started" }, retry];
  expect(projectTimeline(frames(events), true).retry).toEqual(retry);
  expect(
    projectTimeline(frames([...events, { type: "retry_finished" }]), true).retry,
  ).toBeUndefined();
  expect(
    projectTimeline(frames([...events, { type: "turn_finished", status: "failed" }]), true).retry,
  ).toBeUndefined();
});

test("timeline keeps progress, tool batches and parallel child launches in order", () => {
  const read = tool(2, "read", "src/chat.ts");
  const child = {
    task: "Check the public stream",
    title: "Check stream",
    reply: "",
    status: "running" as const,
  };
  const events = frames([
    { type: "text_delta", delta: "I’ll inspect " },
    { type: "text_delta", delta: "the stream." },
    { type: "tool_started", tool: tool(1, "search") },
    { type: "tool_started", tool: read },
    { type: "tool_started", tool: tool(3, "read", read.path) },
    { type: "tool_finished", tool: { ...read, status: "completed" } },
    { type: "subagent_updated", run: { ...child, id: "child-a" } },
    { type: "subagent_updated", run: { ...child, id: "child-b" } },
    { type: "text_delta", delta: "The events are scoped." },
    { type: "subagent_updated", run: { ...child, id: "child-b", status: "completed" } },
    { type: "tool_started", tool: tool(4, "edit", read.path) },
    { type: "text_delta", delta: "The timeline is ready." },
    { type: "turn_finished", status: "completed" },
  ]);

  const live = projectTimeline(events.slice(0, -2), true);
  expect(live.rows.map((row) => row.kind).join(",")).toBe("text,work,subagents,text,work");
  const completed = projectTimeline(events, false);
  expect(completed.rows.map((row) => row.id).join(",")).toBe(
    live.rows.map((row) => row.id).join(","),
  );
  expect(completed.final).toBe("The timeline is ready.");
  const work = completed.rows[1];
  expect(work?.kind === "work" && summarizeWork(work.parts)).toBe(
    "Searched the codebase, read 1 file",
  );
  const agents = completed.rows[2];
  expect(agents?.kind === "subagents" && agents.runs[1]?.status).toBe("completed");
});

test("the permission card is actionable while pending and the command keeps its decision", () => {
  const command = tool(3, "command");
  const approval = {
    approval_id: "approval",
    title: "Run command?",
    summary: "Run tests",
    can_switch_mode: false,
    status: "pending",
  };
  const pending: Event[] = [
    { type: "tool_started", tool: tool(1, "read", "src/chat.ts") },
    { type: "tool_started", tool: tool(2, "edit", "src/chat.ts") },
    { type: "tool_started", tool: command },
    { type: "approval_pending", approval, ordinal: command.ordinal },
  ];
  const waiting = projectTimeline(frames(pending), true);
  expect(waiting.rows.map((row) => row.kind).join(",")).toBe("work,approval");
  const held = waiting.rows[0];
  expect(held?.kind === "work" && summarizeWork(held.parts)).toBe(
    "Read 1 file, changed 1 file, 1 command awaiting approval",
  );

  const denied = projectTimeline(
    frames([
      ...pending,
      { type: "approval_resolved", approval_id: approval.approval_id, status: "denied" },
      { type: "tool_finished", tool: { ...command, status: "failed" } },
    ]),
    false,
  );
  expect(denied.rows.map((row) => row.kind).join(",")).toBe("work");
  const deniedTool = denied.rows[0]?.kind === "work" && denied.rows[0].parts[2];
  expect(deniedTool && deniedTool.kind === "tool" && deniedTool.permission?.status).toBe("denied");

  const approved = projectTimeline(
    frames([
      ...pending,
      {
        type: "approval_resolved",
        approval_id: approval.approval_id,
        status: "approved_for_session",
      },
      { type: "tool_dispatched", ordinal: command.ordinal },
      { type: "tool_finished", tool: { ...command, status: "completed" } },
    ]),
    false,
  );
  expect(approved.rows.map((row) => row.kind).join(",")).toBe("work");
  const batch = approved.rows[0];
  const approvedTool = batch?.kind === "work" && batch.parts[2];
  expect(approvedTool && approvedTool.kind === "tool" && approvedTool.permission?.status).toBe(
    "approved_for_session",
  );
  expect(approvedTool && approvedTool.kind === "tool" && approvedTool.dispatched).toBe(true);

  const remembered = projectTimeline(
    frames([
      { type: "tool_started", tool: command },
      { type: "tool_session_approved", ordinal: command.ordinal },
      { type: "tool_dispatched", ordinal: command.ordinal },
      { type: "tool_finished", tool: { ...command, status: "completed" } },
    ]),
    false,
  );
  expect(remembered.rows.map((row) => row.kind).join(",")).toBe("work");
  const reused = remembered.rows[0]?.kind === "work" && remembered.rows[0].parts[0];
  expect(reused && reused.kind === "tool" && reused.sessionApproved).toBe(true);
});

for (const scope of ["onboarding", "specify", "worker"] as const) {
  test(scope + " replays pending permissions for the exact conversation and turn", () => {
    const target = { scope, id: "conversation" };
    const base = { ...target, turn_id: "operation", seq: 2, ts_ms: 1000 };
    const command = decodeFrame(
      { ...base, seq: 1, event: { type: "tool_started", tool: tool(1, "command") } },
      target,
    );
    if (!command) throw new Error("The command must survive snapshot decoding");
    const approval = {
      approval_id: "request",
      scope,
      conversation_id: target.id,
      turn_id: base.turn_id,
      title: "Allow bash?",
      summary: "Inspect the checkout.",
      status: "pending",
      can_switch_mode: false,
    };
    const event = { type: "approval_pending", ordinal: 1, approval };
    const pending = decodeFrame({ ...base, event }, target);
    if (!pending) throw new Error("The pending request must survive snapshot decoding");
    expect(pendingApprovalIds([command, pending])).toEqual(["request"]);
    expect(projectTimeline([command, pending], true).rows.map((row) => row.kind)).toEqual([
      "work",
      "approval",
    ]);
    expect(decodeFrame({ ...base, turn_id: "other-operation", event }, target)).toBe(undefined);
    expect(decodeFrame({ ...base, id: "other-conversation", event }, target)).toBe(undefined);

    const resolved = decodeFrame(
      {
        ...base,
        seq: 3,
        event: { type: "approval_resolved", approval_id: "request", status: "denied" },
      },
      target,
    );
    if (!resolved) throw new Error("The decision must survive snapshot decoding");
    expect(pendingApprovalIds([command, pending, resolved])).toEqual([]);
    expect(projectTimeline([command, pending, resolved], true).rows.map((row) => row.kind)).toEqual(
      ["work"],
    );
  });
}

test("working time advances while onboarding polls the turn status", async () => {
  const app = await open("../testing/LiveTimerFixture.tsx", {
    width: 950,
    height: 850,
    platform: "linux",
    reducedMotion: true,
    clock: {},
  });
  await app.waitFor("text:Working for <1s…");
  await app.clock!.runFor(2200);
  expect(app.shows("text:Working for 2s…")).toBe(true);
});

test("timeline preview uses sibling accordions and keeps the completed reply outside the fold", async () => {
  const app = await open("../testing/TimelinePreview.tsx", {
    width: 950,
    height: 850,
    platform: "linux",
    reducedMotion: true,
  });
  await app.waitFor("label:Searched the codebase, read 3 files");
  await app.press("label:Thought");
  await app.waitFor("Check whether both clients reach the same verifier.");
  await app.press("label:Searched the codebase, read 3 files");
  await app.waitFor("label:codemode · Trace sign-in validation");
  await app.press("label:Searched the codebase, read 3 files");
  await app.waitUntil(() => !app.shows("label:codemode · Trace sign-in validation"));
  await app.press("label:2 subagents");
  await app.press("label:Open Explore run: Check the API verifier");
  await app.waitFor("text:Open tab Check the API verifier");

  await app.press("Patch approval");
  await app.waitFor("src/config.ts (+1 more)");
  await app.waitFor("-const retries = 2;\n+const retries = 3;");

  await app.press("Waiting for approval");
  await app.waitFor("Permission requested");
  expect(app.shows("label:Ran 1 command")).toBe(false);
  await app.waitFor("text:◇ Awaiting approval");
  await app.press("Allow for this session");
  await app.waitUntil(() => !app.shows("Permission requested"));
  await app.press("label:Worked for 17s");
  await app.waitFor("text:✓ Approved for session");
  await app.waitFor("Both clients now accept the configured audience. All four tests passed.");

  await app.press("Running");
  await app.press("Finish demo turn");
  await app.waitFor("Both clients now accept the configured audience. All four tests passed.");
  await app.waitFor("label:Worked for 15s");
  expect(app.shows("label:Searched the codebase, read 3 files")).toBe(false);
});

const explore: ExploreRun = {
  id: "child",
  preset: "explore",
  provider: "pi",
  model: "kei/fixture",
  title: "Trace Host",
  task: "Find the entry point",
  reply: "Found the entry point.",
  status: "completed",
};

test("saved Code Mode child rows are accepted by the activity decoder", () => {
  expect(
    isChatActivity({
      started_ms: 1000,
      ended_ms: 2000,
      truncated: false,
      calls: [
        {
          ordinal: 1,
          name: "subagent.run",
          kind: "other",
          path: null,
          status: "completed",
          explore_run: explore,
        },
      ],
    }),
  ).toBe(true);
});

test("Explore shows tool activity from the attempt rather than the run ID", () => {
  const attemptFrames = frames([
    { type: "turn_started" },
    { type: "tool_started", tool: tool(1, "read", "AGENTS.md") },
    { type: "tool_finished", tool: { ...tool(1, "read", "AGENTS.md"), status: "completed" } },
    { type: "turn_finished", status: "completed" },
  ]).map((frame) => ({ ...frame, scope: "subagent" as const, id: explore.id, turn_id: "attempt" }));
  const visible = subagentTurns(explore, new Map([["attempt", attemptFrames]]));
  expect(visible[0]?.id).toBe("attempt");
  expect(visible[0]?.frames).toEqual(attemptFrames);
  expect(projectTimeline(visible[0]?.frames ?? [], false).rows[0]?.kind).toBe("work");
});

test("Explore shows assignment once and keeps a successor separate after replay", () => {
  const first = frames([{ type: "turn_finished", status: "interrupted" }]);
  const second = frames([{ type: "turn_started" }]).map((frame) => ({ ...frame, seq: 20 }));
  const turns = subagentTurns(
    { ...explore, status: "running" },
    new Map([
      ["new-attempt", second],
      ["old-attempt", first],
    ]),
  );
  expect(turns.map((turn) => [turn.id, turn.status, turn.task])).toEqual([
    ["old-attempt", "interrupted", explore.task],
    ["new-attempt", "running", ""],
  ]);
  expect(subagentTurns(explore, new Map())[0]?.reply).toBe(explore.reply);
});

test("Explore explains an inactive provider subscription from the terminal event", () => {
  const detail = "403 · subscription_inactive · Your subscription is inactive or expired.";
  const terminal = frames([
    {
      type: "turn_finished",
      status: "failed",
      error: "subscription_inactive",
      error_detail: detail,
    },
  ]);
  const [attempt] = subagentTurns(explore, new Map([["attempt", terminal]]));
  expect(attempt?.status).toBe("failed");
  expect(attempt?.error).toContain("subscription is inactive or expired");
  expect(attempt?.errorDetail).toBe(detail);
});
