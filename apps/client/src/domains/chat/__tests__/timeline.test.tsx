import { expect, open, test } from "nsh/test";
import type { ChatToolActivity } from "~/contracts/chat";
import type { StreamFrame } from "../stream-wire";
import { resolveActivityIcon } from "../parts/activity-icons";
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

test("timeline only counts a command after approval and dispatch", () => {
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
  expect(held?.kind === "work" && summarizeWork(held.parts)).toBe("Read 1 file, changed 1 file");

  const denied = projectTimeline(
    frames([
      ...pending,
      { type: "approval_resolved", approval_id: approval.approval_id, status: "denied" },
      { type: "tool_finished", tool: { ...command, status: "failed" } },
    ]),
    false,
  );
  expect(denied.rows.map((row) => row.kind).join(",")).toBe("work,approval");

  const approved = projectTimeline(
    frames([
      ...pending,
      { type: "approval_resolved", approval_id: approval.approval_id, status: "approved" },
      { type: "tool_dispatched", ordinal: command.ordinal },
      { type: "tool_finished", tool: { ...command, status: "completed" } },
    ]),
    false,
  );
  const batch = approved.rows[2];
  expect(batch?.kind === "work" && summarizeWork(batch.parts)).toBe("Ran 1 command");
});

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
  expect(app.shows("label:codemode · Trace sign-in validation")).toBe(false);
  await app.press("label:2 subagents");
  await app.press("label:Open Explore run: Check the API verifier");
  await app.waitFor("text:Open tab Check the API verifier");

  await app.press("Patch approval");
  await app.waitFor("src/config.ts (+1 more)");
  await app.waitFor("-const retries = 2;\n+const retries = 3;");

  await app.press("Waiting for approval");
  await app.waitFor("Permission requested");
  expect(app.shows("label:Ran 1 command")).toBe(false);
  await app.press("Approve once");
  await app.waitFor("Both clients now accept the configured audience. All four tests passed.");

  await app.press("Running");
  await app.press("Finish demo turn");
  await app.waitFor("Both clients now accept the configured audience. All four tests passed.");
  await app.waitFor("label:Worked for 15s");
  expect(app.shows("label:Searched the codebase, read 3 files")).toBe(false);
});
