import { expect, open, test } from "nsh/test";
import { decodeFrame, type StreamFrame } from "../stream-wire";
import { projectTimeline } from "../timeline";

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
  const frames = [script("read()"), tool(1, "running"), tool(1, "completed", "null")].map(frame)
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
  const result = '{"text":"actual file contents"}';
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
  await app.waitFor("text:" + result);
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
  await app.waitFor('text:"Completed"');
  await app.press("label:read · file-5");
  await app.waitFor("text:Could not read this path");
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
