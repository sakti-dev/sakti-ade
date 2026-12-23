import { expect, open, test } from "nsh/test";
import { decodeFrame, type StreamFrame } from "../stream-wire";
import { projectTimeline } from "../timeline";
import { formatToolOutput } from "../tool-output";
import { resolveActivityIcon } from "../parts/activity-icons";

const origin = "http://127.0.0.1:47735";
const target = { scope: "plan", id: "captain" } as const;
const turnId = "c7a6a005-5845-402c-9794-b52c730022ea";
type Event = StreamFrame["event"];

function frame(event: Event, index: number): StreamFrame {
  return { ...target, turn_id: turnId, seq: index + 1, ts_ms: 1000 + index * 1000, event };
}

function tool(
  ordinal: number,
  status: "running" | "completed" | "failed",
  detail_preview?: string,
  options?: { name: string; path: string | null; kind: "read" | "search" },
): Event {
  return {
    type: status === "running" ? "tool_started" : "tool_finished",
    tool: {
      ordinal,
      kind: "read",
      name: "read",
      path: "file-" + ordinal,
      status,
      parent_script_id: "script",
      ...options,
      ...(detail_preview === undefined ? {} : { detail_preview }),
    },
  };
}

function script(code: string): Event {
  return {
    type: "script_updated",
    script: {
      script_id: "script",
      label: "Inspect files",
      code,
      status: "failed",
      console_output: "parent console",
      return_preview: "parent return",
      error_message: "parent error",
    },
  };
}

// Mount a new Captain transcript from the actual stream history endpoint, not a
// component fed precomputed results. Both WS delivery and history use decodeFrame.
function openTranscript(events: Event[], running = false) {
  return open("../../../App.tsx", {
    width: 1120,
    height: 1020,
    platform: "linux",
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [origin + "/v1/missions?view=board&limit=100"]: { body: { cards: [], next_cursor: null } },
      [origin + "/v1/plan"]: {
        body: {
          turns: [
            {
              request_id: turnId,
              status: running ? "running" : "completed",
              user_text: "Inspect files",
              assistant_text: running ? "" : "Review finished.",
              error_code: null,
            },
          ],
        },
      },
      [origin + "/v1/chat-stream/plan/captain"]: {
        body: { cursor: events.length, events: events.map(frame) },
      },
    },
  });
}

test("a live result updates the existing tool ordinal without replacing the script receipt", () => {
  const frames = [script("read()"), tool(1, "running"), tool(1, "completed", "null")]
    .map(frame)
    .map((wire) => decodeFrame(wire, target)!);
  const batch = projectTimeline(frames, true).rows[0];
  expect(batch?.kind === "work" && batch.parts.length).toBe(2);
  if (batch?.kind !== "work") throw new Error("Expected a grouped script and tool");
  const [parent, child] = batch.parts;
  expect(parent.kind === "script" && parent.script.return_preview).toBe("parent return");
  expect(child.kind === "tool" && child.tool.detail_preview).toBe("null");
});

test("reopening a settled turn shows script and actual tool payloads, not status placeholders", async () => {
  const code = 'await tools.read({path: "file-1"})';
  const result = '{"content":"actual file contents","start_line":1,"tag":"hash"}';
  const rows: Event[] = [
    { type: "turn_started" },
    script(code),
    tool(1, "completed", result),
    tool(2, "completed", "Completed"), // Historical bare success placeholder
    tool(3, "completed"), // No recording
    tool(4, "completed", '"Completed"'), // An actual serialized result
    tool(5, "failed", "Could not read this path"),
    { type: "turn_finished", status: "completed" },
  ];
  const app = await openTranscript(rows);
  await app.waitFor("label:Worked for 7s");
  await app.press("label:Worked for 7s");
  await app.press("label:Read 5 files");
  await app.press("label:codemode · Inspect files");
  await app.waitFor("text:" + code);
  for (const hidden of ["parent console", "parent return", "parent error"]) {
    expect(app.texts().some((line) => line.includes(hidden))).toBe(false);
  }
  const source = app.layout("label:Code Mode source")!;
  expect(source.height).toBeGreaterThan(0);
  expect(source.height).toBeLessThan(300);

  await app.press("label:read · file-1");
  await app.waitFor("text:actual file contents");
  expect(app.texts().some((line) => line.includes("start_line"))).toBe(false);
  const output = app.layout("label:Tool output")!;
  expect(output.height).toBeGreaterThan(0);
  expect(output.height).toBeLessThan(300);
  await app.press("label:read · file-1");
  for (const ordinal of [2, 3]) {
    await app.press("label:read · file-" + ordinal);
    expect(app.shows("label:Tool output")).toBe(false);
    expect(app.shows("text:Completed")).toBe(false);
    expect(app.shows("text:completed")).toBe(false);
  }
  await app.press("label:read · file-4");
  await app.waitFor("text:Completed");
  await app.press("label:read · file-5");
  await app.waitFor("text:Could not read this path");
});

test("root listings and dotted CodeDB results survive stream decoding and render as child rows", async () => {
  const rows: Event[] = [
    { type: "turn_started" },
    script("await ls({path: '.'})"),
    tool(
      1,
      "completed",
      JSON.stringify({
        entries: [
          { name: "docs", kind: "dir" },
          { name: "README.md", kind: "file", size: 123 },
        ],
      }),
      { name: "ls", path: ".", kind: "read" },
    ),
    tool(2, "completed", '{"text":"Route handler: dispatch","meta":"hidden"}', {
      name: "codedb.context",
      path: null,
      kind: "search",
    }),
  ];
  expect(resolveActivityIcon("codedb.context")).toEqual(resolveActivityIcon("codedb_context"));
  const app = await openTranscript(rows, true);
  const group = "label:Searched the codebase, read 1 file";
  await app.waitFor(group);
  await app.press(group);
  await app.press("label:ls · .");
  await app.waitFor("text:docs/\nREADME.md");
  await app.press("label:codedb.context");
  await app.waitFor("text:Route handler: dispatch");
  expect(app.texts().some((line) => line.includes('"meta"') || line.includes('"size"'))).toBe(
    false,
  );
});

test("tool formatter preserves content, clipping, and unknown structured results", () => {
  const cases = [
    [
      "web_fetch",
      '{"content":"Article","url":"https://example.com","truncated":true}',
      "Article",
      true,
    ],
    ["grep", '{"matches":[{"path":"a.ts","line":4,"text":"fn"}]}', "a.ts:4: fn", false],
    ["bash", '{"output":"ok\\n","exit_code":0}', "ok\n", false],
    [
      "bash",
      'Output ID: run-7k3m2x9c4v8n\n{"output":"ok","exit_code":0}',
      "Output ID: run-7k3m2x9c4v8n\n\nok",
      false,
    ],
    ["apply_patch", '{"diff":"+added","modified":["x"]}', "+added", false],
    ["find", '{"files":["a","b"]}', "a\nb", false],
    ["skill.read", '{"content":"# Tests","name":"testing"}', "# Tests", false],
    ["verify.submit_verdict", '{"submitted":true}', "Submitted", false],
    [
      "worker.complete",
      '{"code":"precondition_failed","reason":"Evidence missing"}',
      "Evidence missing",
      false,
    ],
    ["read", '{"content":"Line 1\\nLine 2\\u00… [truncated]', "Line 1\nLine 2", true],
    ["read", '{"anchored_content":"[file#TAG]\\n5:one\\n6:two… [truncated]', "one\ntwo", true],
    ["mcp_example.report", '{"data":2}', '{\n  "data": 2\n}', false],
  ] as const;
  for (const [name, detail_preview, text, truncated] of cases) {
    expect(
      formatToolOutput({
        ordinal: 1,
        status: "completed",
        kind: "read",
        path: null,
        name,
        detail_preview,
      }),
    ).toEqual({ text, truncated });
  }
});

test("stream validation keeps root requests and rejects unsafe paths or malformed namespaces", () => {
  for (const name of ["ls", "find", "grep"]) {
    expect(
      decodeFrame(
        frame(tool(1, "completed", "{}", { name, path: ".", kind: "search" }), 0),
        target,
      ),
    ).not.toBeUndefined();
  }
  for (const [name, path] of [
    ["read", "."],
    ["ls", ".."],
    ["ls", ".git/config"],
    ["codedb..context", null],
  ] as const) {
    expect(
      decodeFrame(frame(tool(1, "completed", "{}", { name, path, kind: "search" }), 0), target),
    ).toBeUndefined();
  }
});

test("web fetch URLs render a safe chat label and keep the tool result", () => {
  const response = JSON.stringify({ content: "Article" });
  const row = tool(1, "completed", response, {
    name: "web_fetch",
    path: "https://user:password@example.com/article?key=hidden",
    kind: "read",
  });
  const event = decodeFrame(frame(row, 0), target)?.event;
  expect(event?.type === "tool_finished" && event.tool.path).toBe("example.com");
  expect(event?.type === "tool_finished" && event.tool.detail_preview).toBe(response);
});

test("long script and tool output scroll inside their own 300 px regions", async () => {
  const long = (prefix: string) =>
    Array.from({ length: 90 }, (_, i) => prefix + (i + 1)).join("\n");
  const code = long("// line ");
  const output = long("result line ");
  const app = await openTranscript(
    [{ type: "turn_started" }, script(code), tool(1, "completed", output)],
    true,
  );
  const group = "label:Read 1 file";
  await app.waitFor(group);
  await app.press(group);
  for (const [button, label] of [
    ["label:codemode · Inspect files", "Code Mode source"],
    ["label:read · file-1", "Tool output"],
  ]) {
    const region = "label:" + label;
    await app.press(button);
    await app.waitFor(region);
    const payload = "id:" + label + " content";
    expect(Math.abs(app.layout(region)!.height - 300)).toBeLessThan(1);
    const before = app.layout(payload)!.y;
    const header = app.layout(group)!.y;
    await app.scroll(region, 160);
    await app.waitUntil(() => (app.layout(payload)?.y ?? before) < before);
    expect(app.layout(group)!.y).toBe(header);
    await app.press(button);
  }
});

test("Explore tab reopens the saved tool output from its distinct attempt ID", async () => {
  const child = {
    id: "6b8a56c5-d687-4e9a-b705-8dfed33bd83f",
    preset: "explore",
    title: "Trace entry point",
    task: "Find the entry point",
    reply: "Entry point found.",
    status: "completed",
    provider: "pi",
    model: "fixture/model",
    started_ms: 1000,
    ended_ms: 5000,
  } as const;
  const attempt = "6da42065-829e-478e-be78-64e08e93f8cb";
  const events: Event[] = [
    { type: "turn_started" },
    { type: "subagent_updated", run: child },
    { type: "turn_finished", status: "completed" },
  ];
  const childEvents: Event[] = [
    { type: "turn_started" },
    tool(1, "completed", '{"content":"entry point source","start_line":1}'),
    { type: "turn_finished", status: "completed" },
  ];
  const app = await open("../../../App.tsx", {
    width: 1120,
    height: 1020,
    platform: "linux",
    reducedMotion: true,
    network: {
      [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
      [origin + "/v1/projects"]: { body: { projects: [] } },
      [origin + "/v1/missions?view=board&limit=100"]: { body: { cards: [], next_cursor: null } },
      [origin + "/v1/plan"]: {
        body: {
          turns: [
            {
              request_id: turnId,
              status: "completed",
              user_text: "Ask Explore",
              assistant_text: "The run finished.",
              error_code: null,
            },
          ],
        },
      },
      [origin + "/v1/chat-stream/plan/captain"]: {
        body: { cursor: events.length, events: events.map(frame) },
      },
      [origin + "/v1/chat-stream/subagent/" + child.id]: {
        body: {
          cursor: childEvents.length,
          events: childEvents.map((event, index) => ({
            ...frame(event, index),
            scope: "subagent",
            id: child.id,
            turn_id: attempt,
          })),
        },
      },
    },
  });
  await app.press("label:Worked for 2s");
  await app.press("label:1 subagent");
  await app.waitFor("label:Open Explore run: Trace entry point");
  for (let i = 0; i < 2; i++) {
    await app.press("label:Open Explore run: Trace entry point");
    await app.waitFor("text:Pi · fixture/model");
    await app.waitFor("label:Worked for 2s");
    await app.press("label:Worked for 2s");
    await app.press("label:Read 1 file");
    await app.press("label:read · file-1");
    await app.waitFor("text:entry point source");
    await app.press("label:Close Explore: Trace entry point");
  }
});
