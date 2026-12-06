import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { Effect, Exit, Scope } from "effect";
import { describe, expect, it } from "vite-plus/test";

import { openDb } from "../db/db.ts";
import { ANTIGRAVITY_SIGN_IN_HINT } from "../harness/acp-dialect.ts";
import type { BlockPayload, ServerEvent } from "../protocol.ts";
import { startRuntime, type RuntimeHandle } from "../runtime.ts";

const HARNESS_SCRIPT_PATH = path.resolve(
  import.meta.dirname,
  "../harness/mock-acp-harness.ts"
);

interface RuntimeAndScope {
  readonly dir: string;
  readonly runtime: RuntimeHandle;
  readonly scope: Scope.Closeable;
}

const startTestRuntime = async (label: string): Promise<RuntimeAndScope> => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), `sakti-${label}-`));
  const scope = Effect.runSync(Scope.make());
  const runtime = await Effect.runPromise(
    startRuntime({
      dbPath: path.join(dir, `${label}.sqlite3`),
      harnessScriptPath: HARNESS_SCRIPT_PATH,
      token: "test-token",
    }).pipe(Scope.provide(scope))
  );
  return { dir, runtime, scope };
};

const stopTestRuntime = async (input: RuntimeAndScope): Promise<void> => {
  await Effect.runPromise(Scope.close(input.scope, Exit.void));
  fs.rmSync(input.dir, { recursive: true, force: true });
};

const seedWorkspace = async (
  runtime: RuntimeHandle,
  workspaceId: string
): Promise<void> => {
  await Effect.runPromise(
    runtime.historyStore.seedWorkspace({
      projectId: "project-1",
      projectName: "Sakti Code",
      projectRootPath: "/tmp/sakti",
      workspaceId,
      workspaceKind: "plan",
      workspaceName: "Plan",
    })
  );
};

const waitForCondition = (
  condition: () => boolean,
  label: string,
  timeoutMs = 10_000
): Promise<void> =>
  new Promise<void>((resolve, reject) => {
    const started = Date.now();
    const interval = setInterval(() => {
      if (condition()) {
        clearInterval(interval);
        resolve();
        return;
      }
      if (Date.now() - started > timeoutMs) {
        clearInterval(interval);
        reject(new Error(`timed out waiting for ${label}`));
      }
    }, 10);
  });

const openWs = async (url: string): Promise<WebSocket> => {
  const ws = new WebSocket(url);
  await new Promise<void>((resolve, reject) => {
    ws.addEventListener("open", () => resolve(), { once: true });
    ws.addEventListener("error", () => reject(new Error("ws open failed")), {
      once: true,
    });
  });
  return ws;
};

const collectEvents = (ws: WebSocket): ServerEvent[] => {
  const events: ServerEvent[] = [];
  ws.addEventListener("message", (message) => {
    events.push(JSON.parse(String(message.data)) as ServerEvent);
  });
  return events;
};

const sendCommand = (ws: WebSocket, command: unknown): void => {
  ws.send(JSON.stringify(command));
};

type ConfigEvent = Extract<ServerEvent, { type: "workspace.config" }>;
type UpdateEvent = Extract<ServerEvent, { type: "acp.update" }>;

const configsOf = (events: readonly ServerEvent[]): ConfigEvent[] =>
  events.filter((e): e is ConfigEvent => e.type === "workspace.config");

const lastConfigOf = (
  events: readonly ServerEvent[]
): ConfigEvent | undefined => configsOf(events).at(-1);

const updatesOf = (events: readonly ServerEvent[]): UpdateEvent[] =>
  events.filter((e): e is UpdateEvent => e.type === "acp.update");

const textOf = (events: readonly ServerEvent[]): string =>
  updatesOf(events)
    .filter((e) => e.payload.kind === "text")
    .map((e) => (e.payload as { text: string }).text)
    .join("");

const permissionPayloadsOf = (
  events: readonly ServerEvent[]
): Extract<BlockPayload, { kind: "permission" }>[] =>
  updatesOf(events)
    .map((e) => e.payload)
    .filter(
      (payload): payload is Extract<BlockPayload, { kind: "permission" }> =>
        payload.kind === "permission" && payload.toolCallId !== undefined
    );

const turnEndsOf = (
  events: readonly ServerEvent[]
): Extract<ServerEvent, { type: "turn.end" }>[] =>
  events.filter(
    (e): e is Extract<ServerEvent, { type: "turn.end" }> =>
      e.type === "turn.end"
  );

const noticeLabelsOf = (events: readonly ServerEvent[]): string[] =>
  updatesOf(events)
    .map((e) => e.payload)
    .filter((payload) => payload.kind === "notice")
    .map((payload) => (payload as { label: string }).label);

const readToolBlocks = async (
  runtime: RuntimeHandle,
  workspaceId: string
): Promise<Extract<BlockPayload, { kind: "tool_call" }>[]> => {
  const response = await fetch(
    `${runtime.httpUrl}/workspaces/${workspaceId}/turns?limit=50&token=test-token`
  );
  const body = (await response.json()) as {
    turns: { blocks: { payload: BlockPayload }[] }[];
  };
  return body.turns
    .flatMap((turn) => turn.blocks)
    .map((block) => block.payload)
    .filter(
      (payload): payload is Extract<BlockPayload, { kind: "tool_call" }> =>
        payload.kind === "tool_call"
    );
};

/** Per-turn harness provenance straight from SQLite (ADR 0001). */
const readTurnHarnesses = (
  dbPath: string,
  workspaceId: string
): readonly (string | null)[] => {
  const { sqlite } = openDb(dbPath);
  try {
    return (
      sqlite
        .prepare(
          "SELECT harness_id FROM turns WHERE workspace_id = ? ORDER BY seq"
        )
        .all(workspaceId) as { harness_id: string | null }[]
    ).map((row) => row.harness_id);
  } finally {
    sqlite.close();
  }
};

const switchHarness = async (
  ws: WebSocket,
  events: readonly ServerEvent[],
  workspaceId: string,
  harnessId: string
): Promise<void> => {
  sendCommand(ws, { type: "workspace.setHarness", workspaceId, harnessId });
  await waitForCondition(
    () => lastConfigOf(events)?.harnessId === harnessId,
    `${harnessId} config`
  );
};

const sendAndWaitForTurn = async (
  ws: WebSocket,
  events: readonly ServerEvent[],
  workspaceId: string,
  text: string
): Promise<void> => {
  const before = turnEndsOf(events).length;
  sendCommand(ws, { type: "chat.send", workspaceId, text });
  await waitForCondition(
    () => turnEndsOf(events).length > before,
    `turn end for ${text}`
  );
};

describe("Antigravity harness end-to-end", () => {
  it("advertises both harnesses over HTTP with capabilities", async () => {
    const runtimeInput = await startTestRuntime("agy-harnesses");
    try {
      const response = await fetch(
        `${runtimeInput.runtime.httpUrl}/harnesses?token=test-token`
      );
      const body = (await response.json()) as {
        harnesses: {
          available: boolean;
          command: string;
          id: string;
          promptSteers: boolean;
        }[];
      };
      expect(body.harnesses.map((h) => h.id)).toStrictEqual([
        "vibe-acp",
        "antigravity",
      ]);
      expect(body.harnesses.map((h) => h.promptSteers)).toStrictEqual([
        false,
        true,
      ]);
      expect(body.harnesses.map((h) => h.command)).toStrictEqual([
        "vibe-acp",
        "agy acp --disable-telemetry",
      ]);
      expect(body.harnesses.every((h) => h.available)).toBe(true);
    } finally {
      await stopTestRuntime(runtimeInput);
    }
  });

  it("switches harness mid-workspace: notice divider, cleared session, meta instructions, per-turn provenance", async () => {
    const runtimeInput = await startTestRuntime("agy-switch");
    const { runtime } = runtimeInput;
    const workspaceId = "ws-agy-switch";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      // First turn runs on the default vibe-acp harness.
      await sendAndWaitForTurn(ws, events, workspaceId, "remember alpha");
      expect(lastConfigOf(events)?.harnessId).toBe("vibe-acp");
      expect(lastConfigOf(events)?.promptSteers).toBe(false);

      await switchHarness(ws, events, workspaceId, "antigravity");
      expect(lastConfigOf(events)?.promptSteers).toBe(true);
      // Handoff hasn't occurred while idle, so no switch divider is emitted yet.
      expect(noticeLabelsOf(events)).toStrictEqual([]);
      const switched = await Effect.runPromise(
        runtime.historyStore.getWorkspaceSession(workspaceId)
      );
      expect(switched?.harnessId).toBe("antigravity");
      expect(switched?.harnessSessionId).toBeNull();

      // The new harness's `session/new` receives the handoff through
      // `_meta.antigravity.systemPrompt.append`, not a prompt prefix, and the
      // `Switched from X to Y` divider is recorded right before that turn.
      await sendAndWaitForTurn(ws, events, workspaceId, "meta_probe");
      const metaText = textOf(events);
      expect(metaText).toContain("SYSTEM_PROMPT_APPEND:");
      expect(metaText).toContain("remember alpha");
      expect(metaText).not.toContain("Previous conversation context");
      expect(noticeLabelsOf(events)).toStrictEqual([
        "Switched from Mistral Vibe to Antigravity",
      ]);

      const metaTurnAck = [...events]
        .reverse()
        .find((event) => event.type === "turn.ack");
      const switchNoticeEvent = events.find(
        (event) =>
          event.type === "acp.update" && event.payload.kind === "notice"
      );
      expect(switchNoticeEvent).toMatchObject({
        beforeTurnId:
          metaTurnAck?.type === "turn.ack" ? metaTurnAck.turnId : "",
        type: "acp.update",
      });

      const turnsResponse = (await (
        await fetch(
          `${runtime.httpUrl}/workspaces/${workspaceId}/turns?limit=50&token=test-token`
        )
      ).json()) as { turns: { userText: string }[] };
      expect(turnsResponse.turns.map((turn) => turn.userText)).toStrictEqual([
        "remember alpha",
        "Switched from Mistral Vibe to Antigravity",
        "meta_probe",
      ]);

      const harnesses = readTurnHarnesses(
        path.join(runtimeInput.dir, "agy-switch.sqlite3"),
        workspaceId
      );
      // Historical turns keep their original harness provenance.
      expect(harnesses).toStrictEqual([
        "vibe-acp",
        "antigravity",
        "antigravity",
      ]);

      ws.close();
    } finally {
      await stopTestRuntime(runtimeInput);
    }
  });

  it("rejects a harness switch while the workspace is streaming", async () => {
    const runtimeInput = await startTestRuntime("agy-switch-busy");
    const { runtime } = runtimeInput;
    const workspaceId = "ws-agy-busy";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      sendCommand(ws, { type: "chat.send", workspaceId, text: "slow_prompt" });
      await waitForCondition(
        () => textOf(events).includes("slow start"),
        "streaming before switch"
      );
      sendCommand(ws, {
        type: "workspace.setHarness",
        workspaceId,
        harnessId: "antigravity",
      });
      await waitForCondition(
        () =>
          events.some(
            (e) =>
              e.type === "server.error" &&
              e.message.includes("switch harnesses once this workspace is idle")
          ),
        "busy switch rejection"
      );
      expect(lastConfigOf(events)?.harnessId).toBe("vibe-acp");
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "slow turn end"
      );

      ws.close();
    } finally {
      await stopTestRuntime(runtimeInput);
    }
  });

  it("renders elicitation/create as an inline question card and answers it", async () => {
    const runtimeInput = await startTestRuntime("agy-elicitation");
    const { runtime } = runtimeInput;
    const workspaceId = "ws-agy-elicitation";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);
      await switchHarness(ws, events, workspaceId, "antigravity");

      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "elicitation_form",
      });
      await waitForCondition(
        () =>
          permissionPayloadsOf(events).some(
            (payload) => payload.question !== undefined
          ),
        "elicitation question card"
      );
      const card = permissionPayloadsOf(events).find(
        (payload) => payload.question !== undefined
      );
      expect(card?.question).toMatchObject({
        message: "Which database should I use?",
      });
      expect(card?.question?.fields).toStrictEqual([
        {
          label: "Engine",
          name: "engine",
          options: [
            { label: "postgres", value: "postgres" },
            { label: "sqlite", value: "sqlite" },
          ],
          type: "choice",
        },
        {
          label: "note",
          name: "note",
          placeholder: "Free text note",
          type: "text",
        },
      ]);
      expect(card?.options.map((option) => option.optionId)).toStrictEqual([
        "accept",
        "decline",
      ]);

      const permissionId = updatesOf(events).find(
        (e) =>
          e.payload.kind === "permission" &&
          (e.payload as { question?: unknown }).question !== undefined
      )?.blockId;
      sendCommand(ws, {
        type: "permission.reply",
        permissionId,
        optionId: "accept",
        content: { engine: "postgres", note: "because" },
      });
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "elicitation turn end"
      );
      expect(textOf(events)).toContain(
        'ELICITATION_ANSWER: {"action":"accept","content":{"engine":"postgres","note":"because"}}'
      );

      ws.close();
    } finally {
      await stopTestRuntime(runtimeInput);
    }
  });

  it("never auto-approves interaction_ prompts, even in full access, and surfaces the security warning", async () => {
    const runtimeInput = await startTestRuntime("agy-interaction");
    const { runtime } = runtimeInput;
    const workspaceId = "ws-agy-interaction";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);
      await switchHarness(ws, events, workspaceId, "antigravity");

      // Standard permissions auto-approve in full access...
      sendCommand(ws, {
        type: "workspace.setConfig",
        workspaceId,
        configId: "mode",
        value: "full_access",
      });
      await sendAndWaitForTurn(ws, events, workspaceId, "needs_permission");
      expect(permissionPayloadsOf(events)).toHaveLength(0);

      // ...but `interaction_` questions still wait for the user.
      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "interaction_question",
      });
      await waitForCondition(
        () => permissionPayloadsOf(events).length > 0,
        "interaction card"
      );
      const card = permissionPayloadsOf(events)[0];
      expect(card?.toolCallId).toBe("interaction_ask_1");
      expect(card?.question?.message).toBe("Ask question: keep the migration?");
      expect(card?.warning).toBe("This command writes outside the workspace.");

      const interactionId = updatesOf(events).find(
        (e) =>
          e.payload.kind === "permission" &&
          (e.payload as { toolCallId?: string }).toolCallId ===
            "interaction_ask_1"
      )?.blockId;
      sendCommand(ws, {
        type: "permission.reply",
        permissionId: interactionId,
        optionId: "allow_once",
      });
      await waitForCondition(
        () => turnEndsOf(events).length >= 2,
        "interaction turn end"
      );
      expect(textOf(events)).toContain(
        'INTERACTION_ANSWER: {"outcome":{"outcome":"selected","optionId":"allow_once"}}'
      );

      ws.close();
    } finally {
      await stopTestRuntime(runtimeInput);
    }
  });

  it("spawns with --dangerously-skip-permissions in full access and recycles on downgrade", async () => {
    const runtimeInput = await startTestRuntime("agy-skip-perms");
    const { runtime } = runtimeInput;
    const workspaceId = "ws-agy-skip";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);
      await switchHarness(ws, events, workspaceId, "antigravity");

      sendCommand(ws, {
        type: "workspace.setConfig",
        workspaceId,
        configId: "mode",
        value: "full_access",
      });
      await sendAndWaitForTurn(ws, events, workspaceId, "report_argv");
      expect(textOf(events)).toContain(
        'ARGV: ["--dangerously-skip-permissions"]'
      );
      expect(textOf(events)).toContain("HARNESS_MODE: antigravity");

      // Downgrading recycles only this workspace's subprocess, then
      // reattaches with `session/resume` (session id kept in SQLite).
      sendCommand(ws, {
        type: "workspace.setConfig",
        workspaceId,
        configId: "mode",
        value: "ask",
      });
      await sendAndWaitForTurn(ws, events, workspaceId, "report_argv");
      const afterDowngrade = textOf(events).slice(
        textOf(events).indexOf("HARNESS_MODE: antigravity") + 1
      );
      expect(afterDowngrade).not.toContain("--dangerously-skip-permissions");

      await sendAndWaitForTurn(ws, events, workspaceId, "resume_probe");
      expect(textOf(events)).toContain('RESUMED_SESSION: "mock-session-1"');

      ws.close();
    } finally {
      await stopTestRuntime(runtimeInput);
    }
  });

  it("steers concurrently instead of cancelling when promptSteers is true", async () => {
    const runtimeInput = await startTestRuntime("agy-steer");
    const { runtime } = runtimeInput;
    const workspaceId = "ws-agy-steer";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);
      await switchHarness(ws, events, workspaceId, "antigravity");

      sendCommand(ws, { type: "chat.send", workspaceId, text: "slow_prompt" });
      await waitForCondition(
        () => textOf(events).includes("slow start"),
        "primary prompt streaming"
      );
      sendCommand(ws, {
        type: "chat.queue",
        workspaceId,
        text: "concurrency_probe",
      });
      await waitForCondition(
        () => events.some((e) => e.type === "queue.updated"),
        "queue snapshot"
      );
      sendCommand(ws, { type: "chat.steer", workspaceId });

      await waitForCondition(
        () => turnEndsOf(events).length >= 2,
        "both turns settled",
        15_000
      );
      // Nothing was cancelled: the steered prompt ran alongside the active one.
      expect(textOf(events)).toContain("MAX_CONCURRENT: 2");
      expect(textOf(events)).toContain("CANCELS: 0");
      expect(turnEndsOf(events).every((e) => e.status === "completed")).toBe(
        true
      );

      const turns = (await (
        await fetch(
          `${runtime.httpUrl}/workspaces/${workspaceId}/turns?limit=50&token=test-token`
        )
      ).json()) as { turns: { status: string; userText: string }[] };
      // Both prompts are their own completed turns (no pre-chat switch divider
      // is emitted when switching harnesses on an empty workspace).
      expect(
        turns.turns.slice(-2).map((turn) => [turn.userText, turn.status])
      ).toStrictEqual([
        ["slow_prompt", "completed"],
        ["concurrency_probe", "completed"],
      ]);
      // Queue drained by the steer.
      expect(
        events.filter((e) => e.type === "queue.updated").at(-1)
      ).toMatchObject({ messages: [] });

      ws.close();
    } finally {
      await stopTestRuntime(runtimeInput);
    }
  });

  it("normalizes Antigravity tool frames into canonical command/cwd/output fields", async () => {
    const runtimeInput = await startTestRuntime("agy-tools");
    const { runtime } = runtimeInput;
    const workspaceId = "ws-agy-tools";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);
      await switchHarness(ws, events, workspaceId, "antigravity");

      await sendAndWaitForTurn(ws, events, workspaceId, "exec_tool");
      const tools = await readToolBlocks(runtime, workspaceId);
      expect(tools).toHaveLength(1);
      expect(tools[0]).toMatchObject({
        exitCode: 2,
        output: "all green",
        rawInput: { command: "pnpm test", cwd: "/tmp/work" },
        status: "completed",
        title: "Run the test suite",
        toolKind: "execute",
        toolName: "execute",
      });

      ws.close();
    } finally {
      await stopTestRuntime(runtimeInput);
    }
  });

  it("maps -32000 Authentication required onto an actionable agy --login error", async () => {
    const runtimeInput = await startTestRuntime("agy-unauth");
    const { runtime } = runtimeInput;
    const workspaceId = "ws-agy-unauth";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);
      await switchHarness(ws, events, workspaceId, "antigravity");

      sendCommand(ws, { type: "chat.send", workspaceId, text: "unauth" });
      await waitForCondition(
        () =>
          events.some(
            (e) =>
              e.type === "server.error" && e.message.includes("agy --login")
          ),
        "sign-in hint"
      );
      const error = events.find(
        (e): e is Extract<ServerEvent, { type: "server.error" }> =>
          e.type === "server.error"
      );
      expect(error?.message).toBe(ANTIGRAVITY_SIGN_IN_HINT);
      await waitForCondition(
        () => turnEndsOf(events).some((e) => e.status === "error"),
        "errored turn"
      );

      ws.close();
    } finally {
      await stopTestRuntime(runtimeInput);
    }
  });

  it("recovers a lost session by replacing the subprocess and replaying the turn once", async () => {
    const lossFile = path.join(
      fs.mkdtempSync(path.join(os.tmpdir(), "sakti-agy-loss-")),
      "lost.marker"
    );
    process.env["SAKTI_MOCK_SESSION_LOSS_FILE"] = lossFile;
    const runtimeInput = await startTestRuntime("agy-session-loss");
    const { runtime } = runtimeInput;
    const workspaceId = "ws-agy-loss";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);
      await switchHarness(ws, events, workspaceId, "antigravity");

      await sendAndWaitForTurn(ws, events, workspaceId, "session_lost");
      expect(textOf(events)).toContain("recovered on a fresh session");
      expect(turnEndsOf(events).every((e) => e.status === "completed")).toBe(
        true
      );
      expect(fs.existsSync(lossFile)).toBe(true);
      // The replacement session is stored freshly, never resumed from the
      // poisoned id.
      const session = await Effect.runPromise(
        runtime.historyStore.getWorkspaceSession(workspaceId)
      );
      expect(session?.harnessSessionId).toBe("mock-session-1");

      ws.close();
    } finally {
      delete process.env["SAKTI_MOCK_SESSION_LOSS_FILE"];
      fs.rmSync(path.dirname(lossFile), { force: true, recursive: true });
      await stopTestRuntime(runtimeInput);
    }
  });

  it("keeps vibe-acp on cancel-for-steer semantics", async () => {
    const runtimeInput = await startTestRuntime("agy-vibe-steer");
    const { runtime } = runtimeInput;
    const workspaceId = "ws-vibe-steer";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "wait-for-cancel steer me instead",
      });
      await waitForCondition(
        () => textOf(events).includes("working until"),
        "streaming before steer"
      );
      sendCommand(ws, { type: "chat.queue", workspaceId, text: "steer me" });
      await waitForCondition(
        () => events.some((e) => e.type === "queue.updated"),
        "queue snapshot"
      );
      sendCommand(ws, { type: "chat.steer", workspaceId });

      await waitForCondition(
        () => turnEndsOf(events).length >= 2,
        "steered turn end"
      );
      expect(turnEndsOf(events).map((e) => e.status)).toStrictEqual([
        "cancelled",
        "completed",
      ]);

      ws.close();
    } finally {
      await stopTestRuntime(runtimeInput);
    }
  });
});
