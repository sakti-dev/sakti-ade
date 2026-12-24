import { expect, open, test } from "nsh/test";
import { decodeRawPage, type RawEvent, type RawRuntime, type RawTimelinePage } from "../context-api";
import { rawReader, type RawState } from "../raw-reader";

import { conversationOperationFor, workerOperationFor, type ContextTurn } from "../useConversationContext";

const a = "02651328-f921-4705-ad69-067e99e76243";
const b = "e5b5e4bc-a7b9-4dcc-8373-1a4a376eaab4";
const origin = "http://127.0.0.1:47735";
const raw = origin + "/v1/conversation-context/";
const event = (seq: number, fields: Partial<RawEvent> = {}): RawEvent => ({
  seq, observed_ms: 150000 - seq, // timestamps run backwards; sequence still wins
  direction: "runtime_to_host", channel: "adapter", kind: "assistant_delta",
  label: "assistant/text", payload: { text: "public" }, script_id: null, call_id: null,
  truncated: false, redacted: false, ...fields,
});
const page = (id: string, runtime: RawRuntime, events: RawEvent[], next: number | null): RawTimelinePage => ({
  operation_id: id, runtime, capture_status: "recorded", events, next_after: next,
});
const legacy = (id: string) => ({
  operation_id: id, transcript: null, prepared_input: {
    captured_ms: 123456, selection: { agent_id: "pi", model: null, options: {} },
    effective_model: null, host_instructions: null, usage: null, adapter_input: { legacy: id },
  }, sakti_tool_calls: [], next_after_tool: null,
});
const turns = [a, b].map((id) => ({
  request_id: id, status: "completed", user_text: "Task " + id, assistant_text: "Saved summary", error_code: null,
}));
const common = {
  [origin + "/v1/health"]: { body: { protocol_version: 1, status: "ok" } },
  [origin + "/v1/projects"]: { body: { projects: [] } },
  [origin + "/v1/missions?view=board&limit=100"]: { body: { cards: [], next_cursor: null } },
  [origin + "/v1/plan"]: { body: { turns } },
  [raw + a]: { body: legacy(a) },
  [raw + b]: { body: legacy(b) },
};
const desktop = { width: 1120, height: 900, platform: "linux" as const, reducedMotion: true };

test("raw decoder rejects stale/mixed pages without touching a legacy tool cursor", () => {
  const base = page(a, "pi", [event(3)], 3);
  for (const runtime of ["pi", "codex", "mistral-vibe"] as const) {
    expect(decodeRawPage(a, 2, { ...base, runtime }).events[0]?.seq).toBe(3);
  }
  for (const input of [
    { ...base, operation_id: b }, { ...base, runtime: "antigravity" }, { ...base, next_after: 2 },
    { ...base, next_after: 4 }, { ...base, events: [event(2)] }, { ...base, events: [event(3), event(3)] },
    { ...base, events: [event(4), event(3)] }, { ...base, events: Array.from({ length: 33 }, (_, i) => event(i + 3)) },
    { ...base, capture_status: "unsupported" }, { ...base, capture_status: "other" },
    ...[{ seq: Number.MAX_SAFE_INTEGER + 1 }, { payload: undefined }, { observed_ms: 0 }, { direction: null },
      { redacted: 1 }, { channel: "unknown" }, { kind: "unknown" }, { call_id: 9 }]
      .map((fields) => ({ ...base, events: [{ ...event(3), ...fields }] })),
  ]) expect(() => decodeRawPage(a, 2, input)).toThrow();
  expect(() => decodeRawPage(a, -1, base)).toThrow();
  expect(decodeRawPage(a, 2, { ...base, events: [event(3, { direction: null, kind: "capture_gap" })] }).events.length).toBe(1);
});

test("a Worker sequence or stale reply never substitutes for its physical generation", () => {
  const turn: ContextTurn = { id: "reply:2", workerGeneration: 2, userText: null, reply: "", status: "running" };
  expect(workerOperationFor(turn, a)).toBe(a);
  expect(workerOperationFor({ ...turn, operationId: a }, undefined)).toBeUndefined();
  expect(workerOperationFor({ ...turn, operationId: b }, a)).toBeUndefined();
  expect(workerOperationFor({ ...turn, workerGeneration: null }, a)).toBeUndefined();
});

test("Context follows the latest recorded operation while keeping the transcript turn ID", () => {
  const turn: ContextTurn = { id: a, userText: null, reply: "", status: "running" };
  expect(conversationOperationFor(turn)).toBe(a);
  expect(conversationOperationFor({ ...turn, continuationIds: [a, b] })).toBe(b);
  expect(conversationOperationFor({ ...turn, operationId: b })).toBe(b);
});

test("changing operations aborts a pending page; late resolution cannot cross tabs", async () => {
  let late!: (page: RawTimelinePage) => void;
  let loading!: AbortSignal;
  const seen: RawState[] = [];
  const one = rawReader(a, s => seen.push(s), async (_id, signal, after) => {
    loading = signal;
    if (!after) return page(a, "pi", [event(1)], 1);
    return new Promise<RawTimelinePage>((resolve) => { late = resolve; });
  });
  await one.read();
  const secondPage = one.read();
  await one.read(); // same cursor already in flight
  one.dispose();
  const two = rawReader(b, s => seen.push(s), async () => page(b, "codex", [event(8)], null));
  await two.read();
  const published = seen.length;
  late(page(a, "pi", [event(9)], null));
  await secondPage;
  expect(loading.aborted).toBe(true);
  expect(seen.length).toBe(published);
  expect(seen.at(-1)?.page?.events.map(e => e.seq)).toEqual([8]);
  two.dispose();
});

test("raw disclosures keep observed order, both tool boundaries, safe JSON and independent paging", async () => {
  const first = [
    event(1, { direction: "host_to_runtime", kind: "prompt", label: "turn/start", payload: { prompt: "observe A" } }),
    event(2),
    event(3, { kind: "tool_call", label: "sakti_codemode", script_id: "s1", call_id: "outer" }),
    event(4, { channel: "codemode", direction: "codemode_to_host", kind: "tool_call", label: "read", call_id: "inner" }),
    event(5),
  ];
  const later = [
    event(6, { channel: "codemode", direction: "host_to_codemode", kind: "tool_result", label: "read", payload: null,
      truncated: true, redacted: true, call_id: "inner" }),
    event(7, { direction: "host_to_runtime", kind: "tool_result", label: "sakti_codemode",
      payload: { output: Array.from({ length: 100 }, (_, i) => "line " + i), printed: "<script>sample</script>" },
      script_id: "s1", call_id: "outer" }),
    event(8, { kind: "turn_end", label: "turn/completed" }),
  ];
  const app = await open("../../../App.tsx", {
    ...desktop, network: {
      ...common, [raw + a + "/raw?after=0"]: { body: page(a, "codex", first, 5) },
      [raw + a + "/raw?after=5"]: { body: page(a, "codex", later, null) },
      [raw + b + "/raw?after=0"]: { body: page(b, "mistral-vibe", [event(1, { label: "session/update", payload: "other operation" })], null) },
    },
  });
  await app.type("id:plan-message", "keep my draft");
  await app.press("label:Context usage"); await app.press("View details");
  await app.press("id:runtime-details-" + a);
  await app.waitFor("Host → Codex · turn/start");
  await app.press("id:raw-event-" + a + "-1");
  expect(app.layout("id:raw-payload-" + a + "-1")!.height).toBeLessThan(300);
  await app.press("id:raw-event-" + a + "-1");
  await app.press("Load more raw messages"); await app.waitFor("Codex → Host · turn/completed");
  await app.press("id:raw-event-" + a + "-6"); await app.waitFor("Payload not available.");
  expect(app.texts().some(t => t.includes("Redacted · Truncated"))).toBe(true);
  await app.press("id:raw-event-" + a + "-7");
  expect(app.texts().some(t => t.includes("<script>sample</script>"))).toBe(true);
  const box = "id:raw-payload-" + a + "-7";
  expect(app.layout(box)!.height).toBeLessThanOrEqual(300);
  await app.scroll(box, 120);
  await app.press("id:runtime-details-" + a);
  await app.press("id:runtime-details-" + b); await app.waitFor("Mistral Vibe → Host · session/update");
  await app.press("id:raw-event-" + b + "-1");
  expect(app.texts().some(t => t.includes("other operation"))).toBe(true);
  expect(app.count("id:raw-event-" + a + "-7")).toBe(0);
  await app.press("Back to chat");
  expect(app.value("id:plan-message")).toBe("keep my draft");
});

for (const [response, hint] of [
    [{ status: 404, body: {} }, "Raw capture unavailable for this turn or Host version."],
    [{ body: { ...page(a, "pi", [], null), capture_status: "not_recorded" } }, "No raw messages were recorded for this turn."],
    [{ body: { ...page(a, "pi", [], null), runtime: null, capture_status: "unsupported" } }, "This runtime does not support raw capture."],
    [{ status: 503, body: {} }, "Could not load raw messages."],
] as const) {
  test("legacy input stays available: " + hint, async () => {
    const app = await open("../../../App.tsx", { ...desktop, network: { ...common, [raw + a + "/raw?after=0"]: response } });
    await app.press("label:Context usage"); await app.press("View details");
    await app.press("id:runtime-details-" + a);
    await app.waitFor(hint);
    await app.press("label:Prepared runtime input");
    expect(app.texts().some(t => t.includes('"legacy"'))).toBe(true);
    expect(app.count("id:raw-event-" + a + "-1")).toBe(0);
    await app.press("Back to chat");
  });
}

test("explicit continuation stays a separate sequence; a reused local row key cannot cross conversations", async () => {
  const child = "e43e5719-9704-4589-a0db-e66cfab293f7";
  const app = await open("./RawSessionFixture.tsx", {
    ...desktop, network: {
      [raw + a]: { body: legacy(a) }, [raw + child]: { body: legacy(child) },
      [raw + a + "/raw?after=0"]: { body: page(a, "pi", [event(1, { label: "prior" })], null) },
      [raw + b + "/raw?after=0"]: { body: page(b, "pi", [event(1, { label: "successor" })], null) },
      [raw + child + "/raw?after=0"]: { body: page(child, "codex", [event(1, { label: "child-only" })], null) },
    },
  });
  await app.press("id:runtime-details-" + a);
  await app.waitFor("Pi → Host · prior");
  await app.waitFor("Pi → Host · successor");
  expect(app.count("id:raw-event-" + a + "-1")).toBe(1);
  expect(app.count("id:raw-event-" + b + "-1")).toBe(1);
  await app.press("Switch fixture conversation");
  await app.waitFor("Child context");
  await app.press("id:runtime-details-" + child);
  await app.waitFor("Codex → Host · child-only");
  expect(app.count("id:raw-event-" + a + "-1")).toBe(0);
  expect(app.count("id:raw-event-" + b + "-1")).toBe(0);
});
