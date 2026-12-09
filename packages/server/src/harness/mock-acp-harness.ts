/**
 * Mock ACP harness used by the ticket-02 tracer: a JSON-RPC stdio subprocess
 * that speaks the subset of the ACP protocol the runtime consumes. Requests
 * and notifications are newline-delimited JSON on stdin/stdout. This file is
 * bundled by `vp pack` into `dist/` and spawned as a plain Node subprocess,
 * so it must stay free of imports.
 */

const SESSION_ID = "mock-session-1";

/**
 * Antigravity (`agy acp`) emulation, selected by `SAKTI_MOCK_HARNESS=antigravity`
 * (the harness registry sets it for script-mode `antigravity` launches). It
 * speaks `session/resume`, `_meta.antigravity.systemPrompt.append`,
 * `elicitation/create`, `interaction_` permission fallbacks, vendor tool keys,
 * and the `-32000 Authentication required` error.
 */
const AGY_MODE = process.env["SAKTI_MOCK_HARNESS"] === "antigravity";
const AGY_SESSION_LOSS_FILE = process.env["SAKTI_MOCK_SESSION_LOSS_FILE"];

// Resilience test triggers (Phases 3-5): hung handshake RPCs, a slow
// `session/load` that streams replay updates then pauses before replying, a
// silent `session/prompt`, a detached child process spawn for containment
// tests, and background tool calls that outlive `session/prompt`
// (`background_work` / `background_wake`, delay via `SAKTI_MOCK_BG_DELAY_MS`).
const HANG_INITIALIZE = process.env["SAKTI_MOCK_HANG_INITIALIZE"] === "1";
const HANG_LOAD = process.env["SAKTI_MOCK_HANG_LOAD"] === "1";
const SLOW_LOAD_REPLAY = process.env["SAKTI_MOCK_SLOW_LOAD_REPLAY"] === "1";
const SLOW_LOAD_REPLY_MS = Number(
  process.env["SAKTI_MOCK_SLOW_LOAD_REPLY_MS"] ?? "1500"
);
const HANG_PROMPT = process.env["SAKTI_MOCK_HANG_PROMPT"] === "1";
// Simulates vibe-acp resuming a session whose turn was interrupted mid-flight:
// the reattached session rejects `session/prompt` with "A turn is already
// running" until a `session/cancel` clears the stale turn.
const STUCK_TURN_ON_LOAD = process.env["SAKTI_MOCK_STUCK_TURN_ON_LOAD"] === "1";
const CRASH_INIT_ONCE_FILE = process.env["SAKTI_MOCK_CRASH_INIT_ONCE_FILE"];
const FAIL_FIRST_PROMPT_FILE = process.env["SAKTI_MOCK_FAIL_FIRST_PROMPT_FILE"];
const UNIQUE_SESSIONS = process.env["SAKTI_MOCK_UNIQUE_SESSIONS"] === "1";

const sleepMs = (ms: number): Promise<void> =>
  new Promise((resolve) => {
    setTimeout(resolve, ms);
  });

/**
 * Streams a few replay `session/update` chunks, then pauses for
 * `SLOW_LOAD_REPLY_MS` before answering `session/load` with `configOptions`:
 * exercises provisional replay-idle readiness plus late config adoption.
 */
const slowLoadReplay = async (requestId: number | undefined): Promise<void> => {
  for (let i = 0; i < 3; i += 1) {
    emitAgentText(`REPLAY_CHUNK_${i} `);
    await sleepMs(20);
  }
  await sleepMs(SLOW_LOAD_REPLY_MS);
  send({
    jsonrpc: "2.0",
    id: requestId,
    result: { configOptions: configOptionsPayload() },
  });
};

const send = (message: unknown): void => {
  process.stdout.write(`${JSON.stringify(message)}\n`);
};

interface JsonRpcMessage {
  id?: number;
  method?: string;
  params?: {
    cwd?: string;
    sessionId?: string;
    prompt?: { type: string; text?: string }[];
    configId?: string;
    value?: string;
    mcpServers?: readonly unknown[];
    _meta?: {
      antigravity?: { systemPrompt?: { append?: string } };
    };
  };
  result?: unknown;
}

let activeSessionId = SESSION_ID;
// True while a reattached session still holds a stale in-flight turn.
let stuckTurn = false;
// Mirrors the `mcpServers` advertised on `session/new` so tests can assert the
// built-in Sakti `/mcp` server (url + scoping headers) reached the harness.
let sessionMcpServers: readonly unknown[] = [];

// Live session config state, mirrored back in every configOptions payload and
// mutated by `session/set_config_option`.
const MODEL_OPTIONS = [
  {
    value: "mistral-large",
    name: "Mistral Large",
    _meta: { thinking_levels: ["low", "medium", "high"] },
  },
  { value: "mistral-small", name: "Mistral Small" },
];
const THINKING_OPTIONS = [
  { value: "low", name: "Low" },
  { value: "medium", name: "Medium" },
  { value: "high", name: "High" },
];
const MODE_OPTIONS = [
  { value: "ask", name: "Ask" },
  { value: "accept_edits", name: "Accept edits" },
  { value: "full_access", name: "Full access" },
];
const currentConfig: Record<string, string> = {
  model: "mistral-large",
  thinking: "medium",
  mode: "ask",
};

const configOptionsPayload = () => [
  {
    id: "model",
    name: "Model",
    currentValue: currentConfig.model,
    options: MODEL_OPTIONS,
  },
  {
    id: "thinking",
    name: "Thinking",
    currentValue: currentConfig.thinking,
    options: THINKING_OPTIONS,
  },
  {
    id: "mode",
    name: "Permission mode",
    currentValue: currentConfig.mode,
    options: MODE_OPTIONS,
  },
];

const pendingResponses = new Map<number, (result: unknown) => void>();
let nextOutboundId = 1000;

const sendRequest = (method: string, params: unknown): Promise<unknown> =>
  new Promise((resolve) => {
    const id = nextOutboundId++;
    pendingResponses.set(id, resolve);
    send({ jsonrpc: "2.0", id, method, params });
  });

/** One `session/update` notification for the active mock session. */
const emitSessionUpdate = (update: Record<string, unknown>): void => {
  send({
    jsonrpc: "2.0",
    method: "session/update",
    params: { sessionId: SESSION_ID, update },
  });
};

const emitTextChunk = (
  sessionUpdate: "agent_message_chunk" | "agent_thought_chunk",
  text: string
): void => {
  emitSessionUpdate({ sessionUpdate, content: { type: "text", text } });
};

const emitAgentText = (text: string): void =>
  emitTextChunk("agent_message_chunk", text);

const emitAgentThought = (text: string): void =>
  emitTextChunk("agent_thought_chunk", text);

const emitUsageUpdate = (used: number | null, size: number | null): void => {
  emitSessionUpdate({ sessionUpdate: "usage_update", used, size });
};

const emitAvailableCommands = (): void => {
  emitSessionUpdate({
    sessionUpdate: "available_commands_update",
    availableCommands: [
      { name: "compact", description: "Compress the conversation so far" },
      { name: "init", description: "Write AGENTS.md for this repository" },
    ],
  });
};

const emitToolCall = (
  toolCallId: string,
  title: string,
  status: string
): void => {
  emitSessionUpdate({
    sessionUpdate: "tool_call",
    toolCallId,
    title,
    kind: "read",
    status,
  });
};

// In-process prompt counter: a recycled subprocess would restart at 1, so
// tests can tell warm (unchanged) from recycled connections apart.
let promptCount = 0;
// Concurrent `session/prompt` requests currently in flight (steering tests).
let inFlightPrompts = 0;
let maxConcurrentPrompts = 0;
// `session/new._meta.antigravity.systemPrompt.append` recorded for assertions.
let standingInstructions: string | null = null;
// Set by `session/resume`; reported on the next prompt so tests can prove the
// harness reattached to the stored session instead of starting a new one.
let resumedSessionId: string | null = null;
let cancelCount = 0;
// Answers returned for `elicitation/create` / `interaction_` requests.
let lastElicitationAnswer: unknown = null;
let lastInteractionAnswer: unknown = null;
let cancelWaiters: Array<(verdict: "cancelled") => void> = [];

const waitForCancelOr = (timeoutMs: number): Promise<"cancelled" | "timeout"> =>
  new Promise((resolve) => {
    let settled = false;
    const finish = (verdict: "cancelled" | "timeout"): void => {
      if (settled) {
        return;
      }
      settled = true;
      cancelWaiters = cancelWaiters.filter((w) => w !== waiter);
      clearTimeout(timer);
      resolve(verdict);
    };
    const waiter = (): void => finish("cancelled");
    const timer = setTimeout(() => finish("timeout"), timeoutMs);
    cancelWaiters.push(waiter);
  });

const respondPrompt = async (
  requestId: number,
  promptText: string
): Promise<void> => {
  inFlightPrompts += 1;
  maxConcurrentPrompts = Math.max(maxConcurrentPrompts, inFlightPrompts);
  try {
    await respondPromptInner(requestId, promptText);
  } finally {
    inFlightPrompts -= 1;
  }
};

const respondPromptInner = async (
  requestId: number,
  promptText: string
): Promise<void> => {
  if (HANG_PROMPT) {
    // Never answers the prompt: exercises the prompt inactivity watchdog.
    return;
  }
  if (stuckTurn) {
    // The reattached session still believes a turn is in flight, mirroring
    // vibe-acp's persisted session state after a crash mid-turn.
    send({
      jsonrpc: "2.0",
      id: requestId,
      error: { code: -32_603, message: "A turn is already running" },
    });
    return;
  }
  if (
    FAIL_FIRST_PROMPT_FILE &&
    AGY_MODE &&
    !existsSync(FAIL_FIRST_PROMPT_FILE)
  ) {
    writeFileSync(FAIL_FIRST_PROMPT_FILE, "failed");
    send({
      jsonrpc: "2.0",
      id: requestId,
      error: { code: -32_603, message: "transient first prompt error" },
    });
    return;
  }
  promptCount += 1;
  if (promptText.includes("spawn_child_sleep")) {
    // Spawns a long-lived detached child (its own process-group leader, but
    // still inside the harness's cgroup) and reports both pids, so
    // containment tests can verify the whole tree is reaped on recycle.
    const child =
      process.platform === "win32"
        ? spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], {
            detached: true,
            stdio: "ignore",
          })
        : spawn("sleep", ["300"], { detached: true, stdio: "ignore" });
    child.unref();
    emitAgentText(`PID: ${process.pid}`);
    emitAgentText(`CHILD_PID: ${child.pid}`);
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("report_pid")) {
    // Lets resilience tests grab the subprocess PID and `process.kill` it
    // while idle to exercise crash detection / auto-respawn.
    emitAgentText(`PID: ${process.pid}`);
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("report_argv")) {
    // Proves which spawn flags reached the harness (`agy` full access).
    emitAgentText(`ARGV: ${JSON.stringify(process.argv.slice(2))}`);
    emitAgentText(`HARNESS_MODE: ${AGY_MODE ? "antigravity" : "vibe-acp"}`);
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("meta_probe")) {
    // Standing instructions arrived as `session/new._meta...systemPrompt.append`.
    emitAgentText(
      `SYSTEM_PROMPT_APPEND: ${JSON.stringify(standingInstructions)}`
    );
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("resume_probe")) {
    emitAgentText(`RESUMED_SESSION: ${JSON.stringify(resumedSessionId)}`);
    emitAgentText(` ACTIVE_SESSION: ${JSON.stringify(activeSessionId)}`);
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("concurrency_probe")) {
    emitAgentText(`MAX_CONCURRENT: ${maxConcurrentPrompts}`);
    emitAgentText(`CANCELS: ${cancelCount}`);
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("exec_tool")) {
    // Antigravity spells tool keys differently; the dialect normalizes them.
    send({
      jsonrpc: "2.0",
      method: "session/update",
      params: {
        sessionId: SESSION_ID,
        update: {
          sessionUpdate: "tool_call",
          toolCallId: "tool-exec-1",
          title: "Run the test suite",
          kind: "execute",
          status: "pending",
          rawInput: { CommandLine: "pnpm test", Cwd: "/tmp/work" },
        },
      },
    });
    send({
      jsonrpc: "2.0",
      method: "session/update",
      params: {
        sessionId: SESSION_ID,
        update: {
          sessionUpdate: "tool_call_update",
          toolCallId: "tool-exec-1",
          title: "Run the test suite",
          kind: "execute",
          status: "completed",
          rawOutput: { combinedOutput: "all green", exit_code: 2 },
        },
      },
    });
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("elicitation_form")) {
    lastElicitationAnswer = await sendRequest("elicitation/create", {
      message: "Which database should I use?",
      requestedSchema: {
        properties: {
          engine: {
            enum: ["postgres", "sqlite"],
            title: "Engine",
            type: "string",
          },
          note: { description: "Free text note", type: "string" },
        },
        required: ["engine"],
        type: "object",
      },
      sessionId: SESSION_ID,
    });
    emitAgentText(
      `ELICITATION_ANSWER: ${JSON.stringify(lastElicitationAnswer)}`
    );
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("interaction_question")) {
    lastInteractionAnswer = await sendRequest("session/request_permission", {
      _meta: {
        "agy.security.warning": "This command writes outside the workspace.",
      },
      options: [
        { name: "Yes", optionId: "allow_once" },
        { name: "No", optionId: "reject_once" },
      ],
      sessionId: SESSION_ID,
      toolCall: {
        title: "Ask question: keep the migration?",
        toolCallId: "interaction_ask_1",
      },
    });
    emitAgentText(
      `INTERACTION_ANSWER: ${JSON.stringify(lastInteractionAnswer)}`
    );
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("security_warning")) {
    await sendRequest("session/request_permission", {
      _meta: { "agy.security.warning": "Removing files inside the repo." },
      options: [
        { name: "Allow once", optionId: "allow_once" },
        { name: "Reject once", optionId: "reject_once" },
      ],
      sessionId: SESSION_ID,
      toolCall: { title: "Delete build output", toolCallId: "tool-warn-1" },
    });
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("unauth")) {
    send({
      jsonrpc: "2.0",
      id: requestId,
      error: { code: -32_000, message: "Authentication required" },
    });
    return;
  }
  if (promptText.includes("session_lost")) {
    // Fails once per machine (a marker file survives the subprocess recycle),
    // so the recovered retry succeeds on the replacement process.
    if (AGY_SESSION_LOSS_FILE && !existsSync(AGY_SESSION_LOSS_FILE)) {
      writeFileSync(AGY_SESSION_LOSS_FILE, "lost");
      send({
        jsonrpc: "2.0",
        id: requestId,
        error: {
          code: -32_602,
          message: "Failed to rebuild agent: plan model not specified",
        },
      });
      return;
    }
    emitAgentText("recovered on a fresh session");
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("mcp_probe")) {
    emitAgentText(`MCP_SERVERS: ${JSON.stringify(sessionMcpServers)}`);
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("Adversarial Review agent")) {
    // Mission verify turns are scripted by markers carried in the spec
    // summary: `mock_review:pass`, `mock_review:issues`, or
    // `mock_review:issues-then-pass` (issues on round 1 only).
    const issuesFirst =
      promptText.includes("mock_review:issues-then-pass") &&
      promptText.includes("Review round 1 of");
    const pass =
      !issuesFirst &&
      (promptText.includes("mock_review:pass") ||
        promptText.includes("mock_review:issues-then-pass"));
    // `SESSION_PROMPT_COUNT` proves the verify ran on a fresh subprocess
    // (a recycled harness restarts its prompt counter at 1).
    const stamp = `\nSESSION_PROMPT_COUNT:${promptCount}`;
    if (pass) {
      emitAgentText(
        `Reviewed the spec, diff, and worktree.${stamp}\nVERIFY_VERDICT: PASS`
      );
    } else {
      emitAgentText(
        `Reviewed the spec, diff, and worktree.${stamp}\nVERIFY_VERDICT: ISSUES\n1. src/app.ts:42 drops the error path.\n2. Missing regression test for the new branch.`
      );
    }
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("Orchestration needs a decision")) {
    // Breaker escalation briefs: stream the acknowledgement, then hold the
    // turn for a fixed window so a second wake arriving meanwhile exercises
    // the Leader's wake queue instead of finding an idle Leader.
    emitAgentText(`Orchestration decision considered: ${promptText.slice(0, 120)}`);
    await waitForCancelOr(5000);
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("count-prompts")) {
    emitAgentText(`count-${promptCount}`);
    emitUsageUpdate(1000 + promptCount * 100, 8000);
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("usage_dedupe")) {
    // Two identical frames coalesce into one workspace.usage event; the
    // size-less frame inherits the last known size (deduped again).
    emitUsageUpdate(500, 8000);
    emitUsageUpdate(500, 8000);
    emitUsageUpdate(600, 8000);
    emitUsageUpdate(600, null);
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.trim().startsWith("/compact")) {
    if (promptText.includes("compact_fail")) {
      emitAgentThought("Compacting conversation...");
      emitAgentText("Summarizing 42 messages...");
      emitUsageUpdate(7900, 8000);
      send({
        jsonrpc: "2.0",
        id: requestId,
        error: { code: -32000, message: "compaction failed: provider error" },
      });
      return;
    }
    if (promptText.includes("compact_cancel")) {
      emitAgentThought("Compacting conversation...");
      const verdict = await waitForCancelOr(5000);
      send({
        jsonrpc: "2.0",
        id: requestId,
        result: {
          stopReason: verdict === "cancelled" ? "cancelled" : "end_turn",
        },
      });
      return;
    }
    // Success: raw compaction churn (suppressed by absorbCompaction) plus a
    // stale pre-compaction spike followed by the real post-compaction usage.
    emitAgentThought("Compacting conversation...");
    emitAgentText("Summarized 42 messages into 3.");
    emitUsageUpdate(7900, 8000);
    emitUsageUpdate(900, 8000);
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (/\bhang\b/u.test(promptText)) {
    // Never answers the prompt request, even after cancel: exercises the
    // server's unwind-timeout recycle fallback. Word-bounded so ordinary
    // prose such as "change" does not look like a hang directive.
    return;
  }
  if (promptText.includes("wait-for-cancel")) {
    emitAgentText("working until cancelled");
    const verdict = await waitForCancelOr(5000);
    if (verdict === "cancelled") {
      send({
        jsonrpc: "2.0",
        id: requestId,
        result: { stopReason: "cancelled" },
      });
      return;
    }
    emitAgentText("finished anyway");
    send({
      jsonrpc: "2.0",
      id: requestId,
      result: { stopReason: "end_turn" },
    });
    return;
  }
  if (promptText.includes("slow_prompt")) {
    // Streams a first delta, pauses so tests can enqueue while streaming,
    // then finishes normally.
    emitAgentText("slow start ");
    await new Promise((resolve) => setTimeout(resolve, 400));
    emitAgentText("slow finish");
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    return;
  }
  if (promptText.includes("multi_step")) {
    send({
      jsonrpc: "2.0",
      method: "session/update",
      params: {
        sessionId: SESSION_ID,
        update: {
          sessionUpdate: "agent_thought_chunk",
          content: { type: "text", text: "Planning tool calls." },
        },
      },
    });
    emitAgentText("Sure, running tools.");
    emitToolCall("tool-a", "Reading a.ts", "pending");
    emitToolCall("tool-a", "Reading a.ts", "completed");
    emitAgentText("First check passed.");
    emitToolCall("tool-b", "Reading b.ts", "pending");
    emitToolCall("tool-b", "Reading b.ts", "completed");
    emitAgentText("Final summary.");
    send({
      jsonrpc: "2.0",
      id: requestId,
      result: { stopReason: "end_turn" },
    });
    return;
  }

  if (promptText.includes("background_work")) {
    // Phase 5: an Antigravity-style background command (`WaitMsBeforeAsync`)
    // is reported as running BEFORE the prompt resolves; the prompt returns
    // `end_turn` while the command still runs, then the terminal update and
    // a follow-up reply stream in afterwards (post-settle).
    const bgDelayMs = Number(process.env["SAKTI_MOCK_BG_DELAY_MS"] ?? "300");
    // Lets resilience tests pin/evict-check the subprocess PID.
    emitAgentText(`PID: ${process.pid}`);
    emitSessionUpdate({
      sessionUpdate: "tool_call",
      toolCallId: "tool-bg-1",
      title: "bin/gates back",
      kind: "execute",
      status: "in_progress",
      rawInput: { CommandLine: "bin/gates back", WaitMsBeforeAsync: 10000 },
    });
    emitAgentText("started background work");
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    setTimeout(() => {
      emitSessionUpdate({
        sessionUpdate: "tool_call_update",
        toolCallId: "tool-bg-1",
        title: "bin/gates back",
        kind: "execute",
        status: "completed",
        rawOutput: { combinedOutput: "gates green", exit_code: 0 },
      });
      emitAgentText("Background work finished: gates green.");
      emitUsageUpdate(1200, 8000);
    }, bgDelayMs);
    return;
  }
  if (promptText.includes("background_wake")) {
    // Phase 5 continuation: the prompt resolves with nothing running, then a
    // background wake arrives unsolicited (chunk + tool call + terminal
    // update) while no turn is active — the hub must open a continuation
    // turn for it.
    const bgDelayMs = Number(process.env["SAKTI_MOCK_BG_DELAY_MS"] ?? "300");
    send({ jsonrpc: "2.0", id: requestId, result: { stopReason: "end_turn" } });
    setTimeout(() => {
      emitAgentText("Woken by background work.");
      emitSessionUpdate({
        sessionUpdate: "tool_call",
        toolCallId: "tool-bg-wake",
        title: "Run start_subagent",
        kind: "other",
        status: "in_progress",
        rawInput: { isBackground: true },
      });
      emitSessionUpdate({
        sessionUpdate: "tool_call_update",
        toolCallId: "tool-bg-wake",
        title: "Run start_subagent",
        kind: "other",
        status: "completed",
      });
      emitUsageUpdate(1300, 8000);
    }, bgDelayMs);
    return;
  }
  if (promptText.includes("needs_permission")) {
    emitToolCall("tool-perm-1", "Running ls", "pending");
    await sendRequest("session/request_permission", {
      sessionId: SESSION_ID,
      toolCall: { toolCallId: "tool-perm-1" },
      options: [
        { optionId: "allow_once", name: "Allow once", kind: "allow_once" },
        {
          optionId: "allow_always",
          name: "Allow always",
          kind: "allow_always",
        },
        { optionId: "reject_once", name: "Reject once", kind: "reject_once" },
      ],
    });
    emitToolCall("tool-perm-1", "Running ls", "completed");
    emitAgentText("Approved and done");
    send({
      jsonrpc: "2.0",
      id: requestId,
      result: { stopReason: "end_turn" },
    });
    return;
  }

  // Stream a few small text deltas so the buffered flush path is exercised.
  emitAgentText("Echo: ");
  emitAgentText(promptText);
  emitUsageUpdate(1000, 8000);
  // Tool calls flush immediately, never buffered.
  emitToolCall("tool-1", `read ${promptText.length} chars`, "pending");
  emitToolCall("tool-1", `read ${promptText.length} chars`, "completed");
  send({
    jsonrpc: "2.0",
    id: requestId,
    result: { stopReason: "end_turn" },
  });
};

const handle = (message: JsonRpcMessage): void => {
  const { id, method, params, result } = message;
  if (method === undefined && id !== undefined) {
    const resolver = pendingResponses.get(id);
    if (resolver !== undefined) {
      pendingResponses.delete(id);
      resolver(result);
    }
    return;
  }
  switch (method) {
    case "initialize": {
      if (CRASH_INIT_ONCE_FILE && !existsSync(CRASH_INIT_ONCE_FILE)) {
        writeFileSync(CRASH_INIT_ONCE_FILE, "crashed");
        process.exit(1);
      }
      if (HANG_INITIALIZE) {
        // Never answers: exercises the startup handshake timeout.
        return;
      }
      send({
        jsonrpc: "2.0",
        id,
        result: AGY_MODE
          ? {
              // Mirrors `agy acp >= 1.5.5` capabilities (research §1).
              agentCapabilities: {
                _meta: {
                  antigravity: { systemPrompt: { append: true }, tier: true },
                },
                auth: { logout: {} },
                loadSession: true,
                promptCapabilities: { audio: false, image: true },
                sessionCapabilities: {
                  close: {},
                  list: {},
                  load: {},
                  resume: {},
                },
              },
              agentInfo: { name: "Antigravity ACP Server", version: "1.5.22" },
              authMethods: ["oauth-personal", "gemini-api-key"],
              protocolVersion: 1,
            }
          : {
              agentCapabilities: {
                loadSession: true,
                sessionCapabilities: { list: {} },
              },
              authMethod: "none",
              protocolVersion: 1,
            },
      });
      return;
    }
    case "session/resume": {
      const targetId = params?.sessionId ?? SESSION_ID;
      if (targetId === "poisoned-session") {
        send({
          jsonrpc: "2.0",
          id,
          error: { code: -32_602, message: "Session not found" },
        });
        return;
      }
      activeSessionId = targetId;
      resumedSessionId = targetId;
      send({
        jsonrpc: "2.0",
        id,
        result: { configOptions: configOptionsPayload() },
      });
      return;
    }
    case "session/new": {
      activeSessionId = UNIQUE_SESSIONS
        ? `mock-${AGY_MODE ? "agy" : "vibe"}-${process.pid}`
        : SESSION_ID;
      resumedSessionId = null;
      sessionMcpServers = Array.isArray(params?.mcpServers)
        ? (params?.mcpServers ?? [])
        : [];
      standingInstructions =
        params?._meta?.antigravity?.systemPrompt?.append ?? null;
      send({
        jsonrpc: "2.0",
        id,
        result: {
          sessionId: activeSessionId,
          configOptions: configOptionsPayload(),
        },
      });
      // Real harnesses announce their slash commands right after the session
      // opens; the hub caches them for the Context pane.
      emitAvailableCommands();
      return;
    }
    case "session/list": {
      send({
        jsonrpc: "2.0",
        id,
        result: {
          sessions: [{ sessionId: "moved-session", cwd: "/moved/cwd" }],
        },
      });
      return;
    }
    case "session/load": {
      const targetId = params?.sessionId ?? SESSION_ID;
      if (targetId === "missing-session") {
        send({
          jsonrpc: "2.0",
          id,
          error: { code: -32602, message: "Session not found" },
        });
        return;
      }
      if (targetId === "moved-session" && params?.cwd !== "/moved/cwd") {
        send({
          jsonrpc: "2.0",
          id,
          error: { code: -32602, message: "Session cwd mismatch" },
        });
        return;
      }
      if (HANG_LOAD) {
        // Never answers: exercises the session/load startup timeout and the
        // session/new fallback.
        return;
      }
      if (SLOW_LOAD_REPLAY) {
        void slowLoadReplay(id);
        return;
      }
      activeSessionId = targetId;
      resumedSessionId = targetId;
      if (STUCK_TURN_ON_LOAD) {
        stuckTurn = true;
      }
      // Simulate vibe-acp replaying prior session chunks during session/load.
      emitAgentText("REPLAYED_OLD_TEXT ");
      emitToolCall("replayed-tool", "Old tool call", "completed");
      send({
        jsonrpc: "2.0",
        id,
        result: { configOptions: configOptionsPayload() },
      });
      return;
    }
    case "session/set_config_option": {
      const configId = params?.configId;
      const value = params?.value;
      if (typeof configId !== "string" || typeof value !== "string") {
        send({
          jsonrpc: "2.0",
          id,
          error: { code: -32602, message: "invalid set_config_option params" },
        });
        return;
      }
      currentConfig[configId] = value;
      // Notify the client side of the settled value, then return the fresh
      // option list (both paths are consumed by the hub).
      send({
        jsonrpc: "2.0",
        method: "session/update",
        params: {
          sessionId: activeSessionId,
          update: { sessionUpdate: "config_option_update", configId, value },
        },
      });
      send({
        jsonrpc: "2.0",
        id,
        result: { configOptions: configOptionsPayload() },
      });
      return;
    }
    case "session/prompt": {
      const text = (params?.prompt ?? [])
        .filter((block) => block.type === "text")
        .map((block) => block.text ?? "")
        .join(" ");
      void respondPrompt(id ?? 0, text);
      return;
    }
    case "session/cancel": {
      // Wake any prompt that is waiting for a cancellation; the mock's prompt
      // then settles with stopReason "cancelled". Sent as a notification (no
      // id) per the ACP spec, so no response frame is required.
      cancelCount += 1;
      stuckTurn = false;
      for (const waiter of cancelWaiters.splice(0)) {
        waiter("cancelled");
      }
      return;
    }
    default: {
      if (id !== undefined) {
        send({
          jsonrpc: "2.0",
          id,
          error: { code: -32601, message: `unknown method: ${String(method)}` },
        });
      }
    }
  }
};

import { spawn } from "node:child_process";
import { existsSync, writeFileSync } from "node:fs";
import readline from "node:readline";

const rl = readline.createInterface({ input: process.stdin });
rl.on("line", (line) => {
  const trimmed = line.trim();
  if (trimmed.length === 0) {
    return;
  }
  try {
    handle(JSON.parse(trimmed) as JsonRpcMessage);
  } catch {
    send({
      jsonrpc: "2.0",
      id: null,
      error: { code: -32700, message: "parse error" },
    });
  }
});
