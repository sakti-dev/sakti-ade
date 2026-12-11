import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { Effect, Exit, Scope } from "effect";
import { describe, expect, it } from "vite-plus/test";

import { openDb } from "../db/db.ts";
import { buildVerifyPrompt } from "../mission/mission-prompts.ts";
import type { BlockPayload, ServerEvent } from "../protocol.ts";
import { startRuntime, type RuntimeHandle } from "../runtime.ts";

const HARNESS_SCRIPT_PATH = path.resolve(
  import.meta.dirname,
  "../harness/mock-acp-harness.ts"
);

const waitFor = async <T>(
  promise: Promise<T>,
  label: string,
  timeoutMs = 10_000
): Promise<T> => {
  let timer: NodeJS.Timeout | undefined;
  try {
    return await Promise.race([
      promise,
      new Promise<never>((_, reject) => {
        timer = setTimeout(
          () => reject(new Error(`timed out waiting for ${label}`)),
          timeoutMs
        );
      }),
    ]);
  } finally {
    clearTimeout(timer);
  }
};

/** Polls `condition` every 10ms until it holds or the timeout elapses. */
const waitForCondition = (
  condition: () => boolean,
  label: string,
  timeoutMs = 10_000
): Promise<void> =>
  waitFor(
    new Promise<void>((resolve) => {
      const interval = setInterval(() => {
        if (condition()) {
          clearInterval(interval);
          resolve();
        }
      }, 10);
    }),
    label,
    timeoutMs
  );

const openWs = async (url: string): Promise<WebSocket> => {
  let lastError: unknown;
  for (let attempt = 0; attempt < 15; attempt += 1) {
    try {
      const ws = new WebSocket(url);
      await new Promise<void>((resolve, reject) => {
        ws.addEventListener("open", () => resolve(), { once: true });
        ws.addEventListener(
          "error",
          () => reject(new Error("ws open failed")),
          {
            once: true,
          }
        );
      });
      return ws;
    } catch (error) {
      lastError = error;
      await new Promise((resolve) => {
        setTimeout(resolve, 25);
      });
    }
  }
  throw lastError instanceof Error ? lastError : new Error("ws open failed");
};

interface RuntimeAndScope {
  readonly runtime: RuntimeHandle;
  readonly scope: Scope.Closeable;
}

const startTestRuntime = async (
  dir: string,
  label: string,
  options?: {
    readonly idleTimeoutMs?: number | undefined;
    readonly noResumeIdleTimeoutMs?: number | undefined;
    readonly maxIdlePinMs?: number | undefined;
    readonly startupTimeoutMs?: number | undefined;
    readonly sessionLoadReplayIdleGapMs?: number | undefined;
    readonly promptInactivityTimeoutMs?: number | undefined;
    readonly postSettleHoldTimeoutMs?: number | undefined;
    readonly postSettleQuietDebounceMs?: number | undefined;
  }
): Promise<RuntimeAndScope> => {
  const scope = Effect.runSync(Scope.make());
  const runtime = await Effect.runPromise(
    startRuntime({
      dbPath: path.join(dir, `${label}.sqlite3`),
      harnessScriptPath: HARNESS_SCRIPT_PATH,
      token: "test-token",
      ...(options?.idleTimeoutMs !== undefined
        ? { idleTimeoutMs: options.idleTimeoutMs }
        : {}),
      ...(options?.noResumeIdleTimeoutMs !== undefined
        ? { noResumeIdleTimeoutMs: options.noResumeIdleTimeoutMs }
        : {}),
      ...(options?.maxIdlePinMs !== undefined
        ? { maxIdlePinMs: options.maxIdlePinMs }
        : {}),
      ...(options?.startupTimeoutMs !== undefined
        ? { startupTimeoutMs: options.startupTimeoutMs }
        : {}),
      ...(options?.sessionLoadReplayIdleGapMs !== undefined
        ? { sessionLoadReplayIdleGapMs: options.sessionLoadReplayIdleGapMs }
        : {}),
      ...(options?.promptInactivityTimeoutMs !== undefined
        ? { promptInactivityTimeoutMs: options.promptInactivityTimeoutMs }
        : {}),
      ...(options?.postSettleHoldTimeoutMs !== undefined
        ? { postSettleHoldTimeoutMs: options.postSettleHoldTimeoutMs }
        : {}),
      ...(options?.postSettleQuietDebounceMs !== undefined
        ? { postSettleQuietDebounceMs: options.postSettleQuietDebounceMs }
        : {}),
    }).pipe(Scope.provide(scope))
  );
  return { runtime, scope };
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

const sendCommand = (ws: WebSocket, command: unknown): void => {
  ws.send(JSON.stringify(command));
};

const collectEvents = (ws: WebSocket): ServerEvent[] => {
  const events: ServerEvent[] = [];
  ws.addEventListener("message", (message) => {
    events.push(JSON.parse(String(message.data)) as ServerEvent);
  });
  return events;
};

const textOf = (events: readonly ServerEvent[]): string =>
  events
    .filter(
      (e): e is Extract<ServerEvent, { type: "acp.update" }> =>
        e.type === "acp.update" && e.payload.kind === "text"
    )
    .map((e) => (e.payload as { kind: "text"; text: string }).text)
    .join("");

/** All events of one payload-less event type (e.g. `turn.end`). */
const eventsOf = <T extends ServerEvent["type"]>(
  events: readonly ServerEvent[],
  type: T
): Extract<ServerEvent, { type: T }>[] =>
  events.filter((e): e is Extract<ServerEvent, { type: T }> => e.type === type);

const turnEndsOf = (
  events: readonly ServerEvent[]
): Extract<ServerEvent, { type: "turn.end" }>[] => eventsOf(events, "turn.end");

const serverErrorsOf = (
  events: readonly ServerEvent[]
): Extract<ServerEvent, { type: "server.error" }>[] =>
  eventsOf(events, "server.error");

const configEventsOf = (
  events: readonly ServerEvent[]
): Extract<ServerEvent, { type: "workspace.config" }>[] =>
  eventsOf(events, "workspace.config");

const permissionRequestsOf = (
  events: readonly ServerEvent[]
): Extract<ServerEvent, { type: "acp.update" }>[] =>
  events.filter(
    (e): e is Extract<ServerEvent, { type: "acp.update" }> =>
      e.type === "acp.update" && e.payload.kind === "permission"
  );

const toolUpdatesOf = (
  events: readonly ServerEvent[]
): Extract<BlockPayload, { kind: "tool_call" }>[] =>
  events
    .filter(
      (e): e is Extract<ServerEvent, { type: "acp.update" }> =>
        e.type === "acp.update" && e.payload.kind === "tool_call"
    )
    .map((e) => e.payload as Extract<BlockPayload, { kind: "tool_call" }>);

const lastConfigOf = (
  events: readonly ServerEvent[]
): Extract<ServerEvent, { type: "workspace.config" }> | undefined =>
  configEventsOf(events).at(-1);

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

interface HistoryTurn {
  readonly id: string;
  readonly userText: string;
  readonly status: string;
  readonly blocks: readonly { readonly payload: BlockPayload }[];
}

/** Persisted turns (with blocks) straight from the HTTP history route. */
const fetchTurns = async (
  runtime: RuntimeHandle,
  workspaceId: string
): Promise<HistoryTurn[]> => {
  const response = await fetch(
    `${runtime.httpUrl}/workspaces/${workspaceId}/turns?limit=50&token=test-token`
  );
  const body = (await response.json()) as { turns: HistoryTurn[] };
  return body.turns;
};

const isProcessAlive = (pid: number): boolean => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

/** First pid the mock harness reported in agent text for `pattern`. */
const extractPidMatching = (
  events: readonly ServerEvent[],
  pattern: RegExp,
  label: string
): number => {
  const match = textOf(events).match(pattern);
  if (match === null) {
    throw new Error(`mock harness did not report its ${label}`);
  }
  return Number(match[1]);
};

const extractPid = (events: readonly ServerEvent[]): number =>
  extractPidMatching(events, /PID: (\d+)/u, "PID");

const extractChildPid = (events: readonly ServerEvent[]): number =>
  extractPidMatching(events, /CHILD_PID: (\d+)/u, "child PID");

const sleep = (ms: number): Promise<void> =>
  new Promise((resolve) => {
    setTimeout(resolve, ms);
  });

describe("ACP lifecycle resilience (Phases 1 & 2)", () => {
  it("silently respawns and reattaches when the harness subprocess is SIGKILLed while idle", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-respawn-"));
    const { runtime, scope } = await startTestRuntime(dir, "respawn");
    const workspaceId = "ws-respawn-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      // Turn 1: learn the subprocess PID.
      sendCommand(ws, { type: "chat.send", workspaceId, text: "report_pid" });
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "first turn.end"
      );
      const pid = extractPid(events);
      expect(isProcessAlive(pid)).toBe(true);

      // Turn 2 on the warm subprocess: the mock's in-process prompt counter
      // proves no respawn happened yet.
      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "count-prompts",
      });
      await waitForCondition(
        () => turnEndsOf(events).length >= 2,
        "second turn.end"
      );
      expect(textOf(events)).toContain("count-2");

      // Kill the harness while the workspace is idle.
      process.kill(pid, "SIGKILL");
      await sleep(300);

      // Turn 3: the hub must detect the dead process, silently recycle, and
      // spawn a fresh subprocess that reattaches via session/load (the
      // SQLite harnessSessionId is preserved).
      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "count-prompts",
      });
      await waitForCondition(
        () => turnEndsOf(events).length >= 3,
        "third turn.end"
      );
      const thirdEnd = turnEndsOf(events).at(-1);
      expect(thirdEnd?.status).toBe("completed");
      // Fresh subprocess: its prompt counter restarted at 1.
      expect(textOf(events)).toContain("count-1");

      // No `server.error` may be emitted for the idle crash + silent respawn.
      expect(serverErrorsOf(events)).toEqual([]);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("reaps the idle subprocess after a fast idle TTL and respawns on the next turn", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-ttl-"));
    const { runtime, scope } = await startTestRuntime(dir, "ttl", {
      idleTimeoutMs: 80,
    });
    const workspaceId = "ws-ttl-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      sendCommand(ws, { type: "chat.send", workspaceId, text: "report_pid" });
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "first turn.end"
      );
      const pid = extractPid(events);
      expect(isProcessAlive(pid)).toBe(true);

      // The idle reaper must kill the subprocess after the 80ms TTL.
      await waitForCondition(
        () => !isProcessAlive(pid),
        "idle eviction",
        5_000
      );

      // The next turn spawns a fresh subprocess (prompt counter resets) and
      // resumes cleanly through the preserved harnessSessionId.
      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "count-prompts",
      });
      await waitForCondition(
        () => turnEndsOf(events).length >= 2,
        "second turn.end"
      );
      const secondEnd = turnEndsOf(events).at(-1);
      expect(secondEnd?.status).toBe("completed");
      expect(textOf(events)).toContain("count-1");
      expect(serverErrorsOf(events)).toEqual([]);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("recovers a reattached session whose stale in-flight turn rejects the prompt", async () => {
    // The mock arms a stale in-flight turn on session/load, mirroring vibe-acp
    // resuming a session that was interrupted mid-turn: the first prompt is
    // rejected with "A turn is already running" until a session/cancel lands.
    process.env["SAKTI_MOCK_STUCK_TURN_ON_LOAD"] = "1";
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-stuck-turn-"));
    const { runtime, scope } = await startTestRuntime(dir, "stuck-turn");
    const workspaceId = "ws-stuck-turn-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      // Turn 1 opens a fresh session and records the subprocess pid.
      sendCommand(ws, { type: "chat.send", workspaceId, text: "report_pid" });
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "first turn.end"
      );
      const pid = extractPid(events);
      expect(isProcessAlive(pid)).toBe(true);

      // Kill the warm subprocess; the next turn reattaches via session/load,
      // which arms the stale in-flight turn.
      process.kill(pid, "SIGKILL");
      await sleep(300);

      // The reattached prompt must cancel the stale turn and retry instead of
      // failing the turn with "A turn is already running".
      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "count-prompts",
      });
      await waitForCondition(
        () => turnEndsOf(events).length >= 2,
        "second turn.end"
      );
      const secondEnd = turnEndsOf(events).at(-1);
      expect(secondEnd?.status).toBe("completed");
      expect(textOf(events)).toContain("count-1");
      expect(serverErrorsOf(events)).toEqual([]);

      ws.close();
    } finally {
      delete process.env["SAKTI_MOCK_STUCK_TURN_ON_LOAD"];
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("pins the idle reaper while an unclaimed permission waits for approval", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-pin-"));
    const { runtime, scope } = await startTestRuntime(dir, "pin", {
      idleTimeoutMs: 400,
    });
    const workspaceId = "ws-pin-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      // Turn 1: learn the subprocess PID.
      sendCommand(ws, { type: "chat.send", workspaceId, text: "report_pid" });
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "first turn.end"
      );
      const pid = extractPid(events);

      // Turn 2 asks for a permission and then blocks awaiting the user's
      // approval (turn stays active, permission stays unclaimed).
      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "needs_permission",
      });
      await waitForCondition(
        () => permissionRequestsOf(events).length >= 1,
        "permission request"
      );
      const permissionId = permissionRequestsOf(events)[0]?.blockId ?? "";
      expect(permissionId.length).toBeGreaterThan(0);

      // Wait well past the 400ms idle TTL: the pending permission (and the
      // active turn) must pin the reaper, so the subprocess stays alive.
      await sleep(1_000);
      expect(isProcessAlive(pid)).toBe(true);

      // Approve: the turn completes and the workspace goes idle, which arms
      // the idle timer again.
      sendCommand(ws, {
        type: "permission.reply",
        permissionId,
        optionId: "allow_once",
      });
      await waitForCondition(
        () => turnEndsOf(events).length >= 2,
        "second turn.end"
      );
      expect(turnEndsOf(events).at(-1)?.status).toBe("completed");

      // Now idle: the reaper evicts the subprocess after the TTL.
      await waitForCondition(
        () => !isProcessAlive(pid),
        "idle eviction",
        5_000
      );

      // The next turn spawns a fresh subprocess that resumes cleanly.
      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "count-prompts",
      });
      await waitForCondition(
        () => turnEndsOf(events).length >= 3,
        "third turn.end"
      );
      expect(turnEndsOf(events).at(-1)?.status).toBe("completed");
      expect(textOf(events)).toContain("count-1");
      expect(serverErrorsOf(events)).toEqual([]);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("ACP resilience (Phases 3 & 4)", () => {
  it("fails a silent prompt via the inactivity watchdog and recycles cleanly", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-watchdog-"));
    const { runtime, scope } = await startTestRuntime(dir, "watchdog", {
      promptInactivityTimeoutMs: 400,
    });
    const workspaceId = "ws-watchdog-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      // The mock never answers a "hang" prompt: the watchdog must fail it.
      sendCommand(ws, { type: "chat.send", workspaceId, text: "hang" });
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "watchdog turn.end"
      );
      expect(turnEndsOf(events).at(-1)?.status).toBe("error");
      expect(
        serverErrorsOf(events).some((e) =>
          e.message.includes("prompt timed out due to inactivity")
        )
      ).toBe(true);

      // The connection was recycled: the next turn runs on a fresh
      // subprocess (prompt counter restarted at 1) and completes.
      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "count-prompts",
      });
      await waitForCondition(
        () => turnEndsOf(events).length >= 2,
        "second turn.end"
      );
      expect(turnEndsOf(events).at(-1)?.status).toBe("completed");
      expect(textOf(events)).toContain("count-1");

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("kills the harness's detached child process when the connection recycles", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-contain-"));
    const { runtime, scope } = await startTestRuntime(dir, "contain", {
      idleTimeoutMs: 300,
    });
    const workspaceId = "ws-contain-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "spawn_child_sleep",
      });
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "first turn.end"
      );
      const pid = extractPid(events);
      const childPid = extractChildPid(events);
      expect(isProcessAlive(pid)).toBe(true);
      expect(isProcessAlive(childPid)).toBe(true);

      // The idle reaper recycles the connection after the 300ms TTL; the
      // containment finalizer must reap the whole tree, not just the leader.
      await waitForCondition(
        () => !isProcessAlive(pid),
        "leader reaped",
        8_000
      );
      await waitForCondition(
        () => !isProcessAlive(childPid),
        "detached child reaped",
        8_000
      );

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("bounds a hung initialize with startupTimeoutMs without wedging the workspace", async () => {
    process.env["SAKTI_MOCK_HANG_INITIALIZE"] = "1";
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-hanginit-"));
    try {
      const { runtime, scope } = await startTestRuntime(dir, "hanginit", {
        startupTimeoutMs: 600,
      });
      const workspaceId = "ws-hanginit-1";
      await seedWorkspace(runtime, workspaceId);

      try {
        const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
        const events = collectEvents(ws);

        const startedAt = Date.now();
        sendCommand(ws, { type: "chat.send", workspaceId, text: "hello" });
        await waitForCondition(
          () => turnEndsOf(events).length >= 1,
          "first turn.end",
          8_000
        );
        const firstElapsed = Date.now() - startedAt;
        // Settled with an error well below "hang forever" (600ms timeout).
        expect(firstElapsed).toBeLessThan(5_000);
        expect(turnEndsOf(events).at(-1)?.status).toBe("error");
        expect(
          serverErrorsOf(events).some((e) => e.message.includes("timed out"))
        ).toBe(true);

        // The workspace is not wedged: a second turn also settles fast
        // (fresh subprocess, same hung initialize, same bounded timeout)
        // instead of blocking forever.
        const secondStart = Date.now();
        sendCommand(ws, { type: "chat.send", workspaceId, text: "again" });
        await waitForCondition(
          () => turnEndsOf(events).length >= 2,
          "second turn.end",
          8_000
        );
        expect(Date.now() - secondStart).toBeLessThan(5_000);
        expect(turnEndsOf(events).at(-1)?.status).toBe("error");

        ws.close();
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    } finally {
      delete process.env["SAKTI_MOCK_HANG_INITIALIZE"];
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("bounds a hung session/load with startupTimeoutMs and falls back to session/new", async () => {
    process.env["SAKTI_MOCK_HANG_LOAD"] = "1";
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-hangload-"));
    try {
      const { runtime, scope } = await startTestRuntime(dir, "hangload", {
        startupTimeoutMs: 600,
        idleTimeoutMs: 300,
      });
      const workspaceId = "ws-hangload-1";
      await seedWorkspace(runtime, workspaceId);

      try {
        const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
        const events = collectEvents(ws);

        // Turn 1 opens a fresh session (no savedSessionId yet) and stores the
        // harnessSessionId in SQLite.
        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "count-prompts",
        });
        await waitForCondition(
          () => turnEndsOf(events).length >= 1,
          "first turn.end"
        );
        expect(turnEndsOf(events).at(-1)?.status).toBe("completed");
        expect(textOf(events)).toContain("count-1");

        // Let the idle reaper recycle the subprocess; the respawned mock
        // still hangs on session/load.
        await sleep(700);

        // Turn 2 reattaches: session/load hangs, startupTimeoutMs fires, and
        // the setup falls back to session/new so the turn still completes.
        const startedAt = Date.now();
        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "count-prompts",
        });
        await waitForCondition(
          () => turnEndsOf(events).length >= 2,
          "second turn.end",
          8_000
        );
        const elapsed = Date.now() - startedAt;
        expect(turnEndsOf(events).at(-1)?.status).toBe("completed");
        // The load timeout actually fired (>= ~startupTimeoutMs) but the
        // turn still finished instead of hanging.
        expect(elapsed).toBeGreaterThanOrEqual(400);
        expect(elapsed).toBeLessThan(7_000);
        // Fresh subprocess after the recycle: the prompt counter restarted,
        // so both turns report count-1 (a warm connection would say count-2).
        expect(textOf(events).match(/count-1/gu)).toHaveLength(2);
        expect(textOf(events)).not.toContain("count-2");
        expect(serverErrorsOf(events)).toEqual([]);

        ws.close();
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    } finally {
      delete process.env["SAKTI_MOCK_HANG_LOAD"];
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("treats session/load as ready on replay idle and adopts late configOptions", async () => {
    process.env["SAKTI_MOCK_SLOW_LOAD_REPLAY"] = "1";
    process.env["SAKTI_MOCK_SLOW_LOAD_REPLY_MS"] = "1500";
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-replay-"));
    try {
      // Default (long) idle TTL: the connection must stay alive so the late
      // session/load response can be adopted after the provisional win.
      const { runtime, scope } = await startTestRuntime(dir, "replay", {
        startupTimeoutMs: 5_000,
        sessionLoadReplayIdleGapMs: 150,
      });
      const workspaceId = "ws-replay-1";
      await seedWorkspace(runtime, workspaceId);

      try {
        const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
        const events = collectEvents(ws);

        // Turn 1: session/new, stores harnessSessionId.
        sendCommand(ws, { type: "chat.send", workspaceId, text: "report_pid" });
        await waitForCondition(
          () => turnEndsOf(events).length >= 1,
          "first turn.end"
        );
        expect(turnEndsOf(events).at(-1)?.status).toBe("completed");
        const pid = extractPid(events);

        // Kill the subprocess while idle: the next turn spawns a fresh mock
        // that replays during session/load and then pauses 1500ms before
        // replying.
        process.kill(pid, "SIGKILL");
        await sleep(300);

        // Turn 2: the replay-idle gap (150ms) must make the load provisionally
        // ready long before the 1500ms reply, so the turn completes fast.
        const startedAt = Date.now();
        sendCommand(ws, { type: "chat.send", workspaceId, text: "hello" });
        await waitForCondition(
          () => turnEndsOf(events).length >= 2,
          "second turn.end",
          8_000
        );
        const elapsed = Date.now() - startedAt;
        expect(turnEndsOf(events).at(-1)?.status).toBe("completed");
        // Provisional readiness: the turn finished before the 1500ms reply.
        expect(elapsed).toBeLessThan(1_100);
        // Replayed chunks stayed suppressed (attach was active during replay).
        expect(textOf(events)).not.toContain("REPLAY_CHUNK");

        // The real session/load response lands late (~1500ms) carrying
        // configOptions: the hub adopts them and broadcasts workspace.config
        // after the turn ended.
        const endIndex = events.length;
        await waitForCondition(
          () =>
            configEventsOf(events.slice(endIndex)).some((e) =>
              e.configOptions.some((option) => option.id === "model")
            ),
          "late config adoption broadcast",
          8_000
        );

        ws.close();
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    } finally {
      delete process.env["SAKTI_MOCK_SLOW_LOAD_REPLAY"];
      delete process.env["SAKTI_MOCK_SLOW_LOAD_REPLY_MS"];
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("ACP resilience (Phase 5: post-settle continuation & background work)", () => {
  it("keeps the subprocess pinned past the idle TTL while a background tool outlives session/prompt, then persists the follow-up reply", async () => {
    process.env["SAKTI_MOCK_BG_DELAY_MS"] = "800";
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-bgwork-"));
    try {
      const { runtime, scope } = await startTestRuntime(dir, "bgwork", {
        idleTimeoutMs: 300,
        postSettleQuietDebounceMs: 100,
        postSettleHoldTimeoutMs: 8_000,
      });
      const workspaceId = "ws-bgwork-1";
      await seedWorkspace(runtime, workspaceId);

      try {
        const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
        const events = collectEvents(ws);
        await switchHarness(ws, events, workspaceId, "antigravity");

        // Antigravity-mode mock: a `WaitMsBeforeAsync` background command is
        // reported as running BEFORE the prompt resolves; the prompt returns
        // end_turn while the command still runs.
        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "background_work",
        });
        await waitForCondition(
          () =>
            toolUpdatesOf(events).some(
              (tool) =>
                tool.toolCallId === "tool-bg-1" && tool.status === "pending"
            ),
          "background tool pending"
        );
        const pid = extractPid(events);
        expect(isProcessAlive(pid)).toBe(true);

        // Well past the 300ms idle TTL: the running background tool pins the
        // reaper and finalization is deferred, so the subprocess stays alive
        // and no turn.end has fired yet.
        await sleep(600);
        expect(isProcessAlive(pid)).toBe(true);
        expect(turnEndsOf(events)).toHaveLength(0);

        // The terminal tool update + follow-up reply stream in post-settle
        // through the held turn; after the quiet debounce the turn finalizes.
        await waitForCondition(
          () => turnEndsOf(events).length >= 1,
          "held turn.end",
          6_000
        );
        expect(turnEndsOf(events).at(-1)?.status).toBe("completed");
        expect(textOf(events)).toContain("started background work");
        expect(textOf(events)).toContain(
          "Background work finished: gates green."
        );
        expect(
          toolUpdatesOf(events).some(
            (tool) =>
              tool.toolCallId === "tool-bg-1" && tool.status === "completed"
          )
        ).toBe(true);

        // Verified persisted in SQLite, not just broadcast over WS.
        const turns = await fetchTurns(runtime, workspaceId);
        const bgTurn = turns.find(
          (turn) => turn.userText === "background_work"
        );
        expect(bgTurn?.status).toBe("completed");
        const persistedText = (bgTurn?.blocks ?? [])
          .map((block) => block.payload)
          .filter(
            (payload): payload is Extract<BlockPayload, { kind: "text" }> =>
              payload.kind === "text"
          )
          .map((payload) => payload.text)
          .join("");
        expect(persistedText).toContain(
          "Background work finished: gates green."
        );
        const persistedTools = (bgTurn?.blocks ?? [])
          .map((block) => block.payload)
          .filter(
            (
              payload
            ): payload is Extract<BlockPayload, { kind: "tool_call" }> =>
              payload.kind === "tool_call"
          );
        expect(
          persistedTools.some(
            (tool) =>
              tool.toolCallId === "tool-bg-1" && tool.status === "completed"
          )
        ).toBe(true);

        // Once idle again, the reaper evicts the subprocess after the TTL.
        await waitForCondition(
          () => !isProcessAlive(pid),
          "idle eviction after settle",
          5_000
        );
        expect(serverErrorsOf(events)).toEqual([]);

        ws.close();
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    } finally {
      delete process.env["SAKTI_MOCK_BG_DELAY_MS"];
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("opens a continuation turn for unsolicited post-settle frames when no turn is active", async () => {
    process.env["SAKTI_MOCK_BG_DELAY_MS"] = "400";
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-bgwake-"));
    try {
      const { runtime, scope } = await startTestRuntime(dir, "bgwake", {
        postSettleQuietDebounceMs: 100,
      });
      const workspaceId = "ws-bgwake-1";
      await seedWorkspace(runtime, workspaceId);

      try {
        const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
        const events = collectEvents(ws);
        await switchHarness(ws, events, workspaceId, "antigravity");

        // The prompt resolves immediately with nothing running, so the first
        // turn ends normally...
        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "background_wake",
        });
        await waitForCondition(
          () => turnEndsOf(events).length >= 1,
          "first turn.end"
        );
        expect(turnEndsOf(events).at(-1)?.status).toBe("completed");

        // ...then a background wake arrives with NO active turn: the hub
        // opens a continuation turn, persists the frames, and finalizes it
        // after the quiet debounce.
        await waitForCondition(
          () => turnEndsOf(events).length >= 2,
          "continuation turn.end",
          6_000
        );
        expect(turnEndsOf(events).at(-1)?.status).toBe("completed");
        expect(textOf(events)).toContain("Woken by background work.");
        expect(
          toolUpdatesOf(events).some(
            (tool) =>
              tool.toolCallId === "tool-bg-wake" && tool.status === "completed"
          )
        ).toBe(true);

        const turns = await fetchTurns(runtime, workspaceId);
        const continuation = turns.find((turn) =>
          turn.userText.includes("background work continuation")
        );
        expect(continuation?.status).toBe("completed");
        const continuationText = (continuation?.blocks ?? [])
          .map((block) => block.payload)
          .filter(
            (payload): payload is Extract<BlockPayload, { kind: "text" }> =>
              payload.kind === "text"
          )
          .map((payload) => payload.text)
          .join("");
        expect(continuationText).toContain("Woken by background work.");
        expect(serverErrorsOf(events)).toEqual([]);

        ws.close();
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    } finally {
      delete process.env["SAKTI_MOCK_BG_DELAY_MS"];
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("records interrupted background work on restart and notes it in the next handoff summary", async () => {
    process.env["SAKTI_MOCK_BG_DELAY_MS"] = "60000";
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-bgnote-"));
    try {
      const workspaceId = "ws-bgnote-1";
      const first = await startTestRuntime(dir, "bgnote");
      await seedWorkspace(first.runtime, workspaceId);
      {
        const ws = await openWs(`${first.runtime.wsUrl}?token=test-token`);
        const events = collectEvents(ws);
        await switchHarness(ws, events, workspaceId, "antigravity");
        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "background_work",
        });
        await waitForCondition(
          () =>
            toolUpdatesOf(events).some(
              (tool) =>
                tool.toolCallId === "tool-bg-1" && tool.status === "pending"
            ),
          "background tool pending"
        );
        ws.close();
      }
      // Abrupt "restart": tear the runtime down while the turn is still
      // streaming and the background tool still running.
      await Effect.runPromise(Scope.close(first.scope, Exit.void));

      // Boot a fresh runtime on the same DB: boot recovery marks the turn
      // interrupted and records the unfinished background tool.
      const second = await startTestRuntime(dir, "bgnote");
      try {
        const summary = await Effect.runPromise(
          second.runtime.historyStore.buildHandoffSummary(
            workspaceId,
            "no-such-turn"
          )
        );
        expect(summary).toContain(
          "Background work interrupted by restart: bin/gates back"
        );
        // The note is consumed once: a second handoff omits it.
        const again = await Effect.runPromise(
          second.runtime.historyStore.buildHandoffSummary(
            workspaceId,
            "no-such-turn"
          )
        );
        expect(again).not.toContain("Background work interrupted");
      } finally {
        await Effect.runPromise(Scope.close(second.scope, Exit.void));
      }
    } finally {
      delete process.env["SAKTI_MOCK_BG_DELAY_MS"];
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("records cancelled background work on chat.cancel and notes it in the handoff summary", async () => {
    process.env["SAKTI_MOCK_BG_DELAY_MS"] = "60000";
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-bgcancel-"));
    try {
      const { runtime, scope } = await startTestRuntime(dir, "bgcancel", {
        postSettleHoldTimeoutMs: 60_000,
      });
      const workspaceId = "ws-bgcancel-1";
      await seedWorkspace(runtime, workspaceId);

      try {
        const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
        const events = collectEvents(ws);
        await switchHarness(ws, events, workspaceId, "antigravity");

        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "background_work",
        });
        await waitForCondition(
          () =>
            toolUpdatesOf(events).some(
              (tool) =>
                tool.toolCallId === "tool-bg-1" && tool.status === "pending"
            ),
          "background tool pending"
        );

        // `chat.cancel` interrupts the held turn while the background tool
        // still runs: the turn settles cancelled and the work is recorded.
        sendCommand(ws, { type: "chat.cancel", workspaceId });
        await waitForCondition(
          () => turnEndsOf(events).length >= 1,
          "cancelled turn.end"
        );
        expect(turnEndsOf(events).at(-1)?.status).toBe("cancelled");

        const summary = await Effect.runPromise(
          runtime.historyStore.buildHandoffSummary(workspaceId, "no-such-turn")
        );
        expect(summary).toContain("Background work cancelled: bin/gates back");

        ws.close();
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    } finally {
      delete process.env["SAKTI_MOCK_BG_DELAY_MS"];
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("ACP resilience (Phase 6: pre-dispatch crash recovery & handshake retry)", () => {
  it.each([
    "completed legacy build",
    "interrupted later review",
    "review harness error",
    "completed turn with unapplied verdict",
    "global resume of parked review",
    "parked review with interrupted Leader",
  ])("recovers %s through Resume All", async (scenario) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-review-resume-"));
    const label = "review-resume";
    const dbPath = path.join(dir, `${label}.sqlite3`);
    const workspaceId = "review-mission";
    const specSummary = "mock_review:pass";
    const verifyPrompt = (round: number) =>
      buildVerifyPrompt({ diff: "", maxRounds: 3, round, specSummary, worktreePath: null });
    const pendingReview =
      scenario === "global resume of parked review" ||
      scenario === "parked review with interrupted Leader";
    try {
      const first = await startTestRuntime(dir, label);
      try {
        await seedWorkspace(first.runtime, workspaceId);
        const { sqlite } = openDb(dbPath);
        try {
          sqlite
            .prepare(`UPDATE workspaces SET phase = 'build', status = 'in_progress',
            kind = 'mission', spec_summary = ? WHERE id = ?`)
            .run(specSummary, workspaceId);
          sqlite
            .prepare(`INSERT INTO orchestration_runs(id, mission_workspace_id, mode, status, completed_at)
            VALUES ('r', ?, 'dag', 'completed', CURRENT_TIMESTAMP)`)
            .run(workspaceId);
          sqlite.exec(`INSERT INTO orchestration_tasks(id, run_id, key, title, description, role, status)
            VALUES ('t', 'r', 'task', 'Task', 'Task', 'worker', 'completed')`);
          if (scenario !== "completed legacy build") {
            sqlite.exec("INSERT INTO orchestration_review_handoffs(run_id) VALUES ('r')");
          }
          const history = first.runtime.historyStore;
          if (scenario === "parked review with interrupted Leader") {
            const leader = await Effect.runPromise(
              history.createTurn(workspaceId, "Finish building"),
            );
            await Effect.runPromise(history.markTurnDispatched(leader.turnId));
          } else if (!pendingReview && scenario !== "completed legacy build") {
            const initial = await Effect.runPromise(
              history.createTurn(workspaceId, verifyPrompt(1), { round: 1, runId: "r" }),
            );
            const status = scenario === "review harness error" ? "error" : "completed";
            await Effect.runPromise(history.completeTurn(initial.turnId, status));
            if (scenario === "interrupted later review") {
              sqlite
                .prepare("UPDATE workspaces SET verify_round = 1 WHERE id = ?")
                .run(workspaceId);
              // Before turn metadata existed, later rounds had ordinary UUIDs.
              const later = await Effect.runPromise(
                history.createTurn(workspaceId, verifyPrompt(2)),
              );
              await Effect.runPromise(history.markTurnDispatched(later.turnId));
            }
          }
        } finally {
          sqlite.close();
        }
      } finally {
        await Effect.runPromise(Scope.close(first.scope, Exit.void));
      }

      const second = await startTestRuntime(dir, label);
      try {
        const ws = await openWs(`${second.runtime.wsUrl}?token=test-token`);
        const { sqlite } = openDb(dbPath);
        try {
          const events = collectEvents(ws);
          if (pendingReview) {
            sendCommand(ws, { type: "workspace.subscribe", workspaceId });
            await expect
              .poll(() =>
                eventsOf(events, "interrupted.summary")
                  .at(-1)
                  ?.workspaces.some((workspace) => workspace.workspaceId === workspaceId),
              )
              .toBe(true);
            expect(
              sqlite.prepare("SELECT status FROM orchestration_runs WHERE id = 'r'").get()?.status,
            ).toBe("interrupted");
          }
          sendCommand(
            ws,
            pendingReview
              ? { type: "workspace.resume" }
              : {
                  type: "workspace.resume",
                  workspaceIds: [workspaceId],
                },
          );
          await expect
            .poll(
              () =>
                sqlite.prepare("SELECT status FROM workspaces WHERE id = ?").get(workspaceId)
                  ?.status,
              { timeout: 3000 },
            )
            .toBe("in_review");
          expect(
            sqlite.prepare("SELECT count(*) AS count FROM orchestration_attempts").get()?.count,
          ).toBe(0);
          const turns = await fetchTurns(second.runtime, workspaceId);
          expect(turns.at(-1)?.userText).toContain("Adversarial Review agent");
          expect(
            sqlite.prepare("SELECT verify_round FROM turns WHERE workspace_id = ? ORDER BY seq DESC LIMIT 1")
              .get(workspaceId)?.verify_round,
          ).toBe(scenario === "interrupted later review" ? 2 : 1);
          expect(
            turns.some((turn) => turn.userText.startsWith("The previous turn was interrupted")),
          ).toBe(false);
        } finally {
          ws.close();
          sqlite.close();
        }
      } finally {
        await Effect.runPromise(Scope.close(second.scope, Exit.void));
      }
    } finally {
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });

  it.each([false, true])("offers resume and processes the reviewer verdict (completed legacy continuation: %s)", async (legacy) => {
    const dir = fs.mkdtempSync(
      path.join(os.tmpdir(), "sakti-review-reservation-")
    );
    const label = "review-crash";
    const workspaceId = "review-mission";
    try {
      const first = await startTestRuntime(dir, label);
      try {
        await seedWorkspace(first.runtime, workspaceId);
        const opened = openDb(path.join(dir, `${label}.sqlite3`));
        try {
          opened.sqlite
            .prepare(
              "UPDATE workspaces SET phase = 'build', status = 'in_progress', kind = 'mission' WHERE id = ?"
            )
            .run(workspaceId);
          opened.sqlite
            .prepare(
              "INSERT INTO orchestration_runs(id, mission_workspace_id, mode, status) VALUES ('r', ?, 'dag', 'completed')"
            )
            .run(workspaceId);
          opened.sqlite.exec(
            "INSERT INTO orchestration_tasks(id, run_id, key, title, description, role, status) VALUES ('t','r','task','Task','Task','worker','completed')"
          );
          opened.sqlite.exec(
            "INSERT INTO orchestration_review_handoffs(run_id) VALUES ('r')"
          );
          const reserve = () =>
            Effect.runPromise(
              first.runtime.historyStore.createTurn(
                workspaceId,
                "Adversarial Review agent: mock_review:pass",
                { round: 1, runId: "r" }
              )
            );
          const created = await reserve();
          expect(created.turnId).toBe("review:r");
          await expect(reserve()).rejects.toThrow();
          if (legacy) {
            opened.sqlite.exec("UPDATE turns SET status = 'interrupted' WHERE id = 'review:r'");
            opened.sqlite.exec("UPDATE orchestration_review_handoffs SET state = 'failed' WHERE run_id = 'r'");
            const continuation = await Effect.runPromise(first.runtime.historyStore.createTurn(
              workspaceId, "The previous turn was interrupted by an application restart before it completed. Continue the original request from where it stopped without repeating completed work. Original request: Adversarial Review agent: mock_review:pass"
            ));
            await Effect.runPromise(first.runtime.historyStore.completeTurn(continuation.turnId, "completed"));
          }
          expect(
            opened.sqlite
              .prepare("SELECT phase FROM workspaces WHERE id = ?")
              .get(workspaceId)?.phase
          ).toBe("verify");
        } finally {
          opened.sqlite.close();
        }
      } finally {
        await Effect.runPromise(Scope.close(first.scope, Exit.void));
      }
      const second = await startTestRuntime(dir, label);
      try {
        expect(
          await Effect.runPromise(
            second.runtime.historyStore.listQueuedMessages(workspaceId)
          )
        ).toEqual([]);
        const turns = await fetchTurns(second.runtime, workspaceId);
        expect(turns).toHaveLength(legacy ? 2 : 1);
        const resumable = await Effect.runPromise(second.runtime.historyStore.listInterruptedWorkspaces());
        expect(resumable.map((entry) => entry.workspaceId)).toEqual([workspaceId]);
        // `workspace.resume` must revive the interrupted reviewer turn
        // instead of replaying it as an ordinary user message.
        const ws = await openWs(`${second.runtime.wsUrl}?token=test-token`);
        const opened = openDb(path.join(dir, `${label}.sqlite3`));
        try {
          sendCommand(ws, {
            type: "workspace.resume",
            workspaceIds: [workspaceId],
          });
          await waitForCondition(
            () =>
              Boolean(
                opened.sqlite
                  .prepare(
                    "SELECT 1 FROM turns WHERE workspace_id = ? AND id LIKE 'review:r:%'"
                  )
                  .get(workspaceId)
              ),
            "explicit resume creates a reviewer turn"
          );
          expect(
            opened.sqlite
              .prepare(
                "SELECT state FROM orchestration_review_handoffs WHERE run_id = 'r'"
              )
              .get()?.state
          ).toBe("accepted");
          await waitForCondition(() => opened.sqlite.prepare("SELECT status FROM workspaces WHERE id = ?").get(workspaceId)?.status === "in_review", "review verdict processed");
          expect(await Effect.runPromise(second.runtime.historyStore.listInterruptedWorkspaces())).toEqual([]);
        } finally {
          ws.close();
          opened.sqlite.close();
        }
      } finally {
        await Effect.runPromise(Scope.close(second.scope, Exit.void));
      }
    } finally {
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });

  it("separates dispatched vs undispatched crashes on restart and restores undispatched turns into queued_messages", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-predispatch-"));
    try {
      const wsDispatched = "ws-crash-dispatched";
      const wsUndispatched = "ws-crash-undispatched";
      const first = await startTestRuntime(dir, "predispatch");
      await seedWorkspace(first.runtime, wsDispatched);
      await seedWorkspace(first.runtime, wsUndispatched);

      const dispatchedTurn = await Effect.runPromise(
        first.runtime.historyStore.createTurn(
          wsDispatched,
          "sent before abrupt crash"
        )
      );
      await Effect.runPromise(
        first.runtime.historyStore.markTurnDispatched(dispatchedTurn.turnId)
      );

      await Effect.runPromise(
        first.runtime.historyStore.createTurn(
          wsUndispatched,
          "unsent pre-dispatch prompt"
        )
      );
      await Effect.runPromise(
        first.runtime.historyStore.enqueueQueuedMessage({
          workspaceId: wsUndispatched,
          text: "queued after unsent",
        })
      );

      // Simulate restart while both turns are still `'streaming'`.
      await Effect.runPromise(Scope.close(first.scope, Exit.void));

      const second = await startTestRuntime(dir, "predispatch");
      try {
        const interrupted = await Effect.runPromise(
          second.runtime.historyStore.listInterruptedWorkspaces()
        );
        expect(interrupted.map((entry) => entry.workspaceId)).toEqual([
          wsDispatched,
        ]);

        const undispatchedTurns = await fetchTurns(
          second.runtime,
          wsUndispatched
        );
        expect(undispatchedTurns[0]?.status).toBe("cancelled");

        const restoredQueue = await Effect.runPromise(
          second.runtime.historyStore.listQueuedMessages(wsUndispatched)
        );
        expect(restoredQueue.map((item) => item.text)).toEqual([
          "unsent pre-dispatch prompt",
          "queued after unsent",
        ]);
      } finally {
        await Effect.runPromise(Scope.close(second.scope, Exit.void));
      }
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("retries once on mid-handshake crash before prompt dispatch without surfacing server.error", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-hsretry-"));
    const crashMarker = path.join(dir, "crashed-once");
    process.env["SAKTI_MOCK_CRASH_INIT_ONCE_FILE"] = crashMarker;
    try {
      const { runtime, scope } = await startTestRuntime(dir, "hsretry");
      const workspaceId = "ws-hsretry-1";
      await seedWorkspace(runtime, workspaceId);

      try {
        const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
        const events = collectEvents(ws);

        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "hello after handshake crash",
        });
        await waitForCondition(
          () => turnEndsOf(events).length >= 1,
          "handshake retry turn.end"
        );
        expect(turnEndsOf(events).at(-1)?.status).toBe("completed");
        expect(textOf(events)).toContain("hello after handshake crash");
        expect(serverErrorsOf(events)).toEqual([]);
        expect(fs.existsSync(crashMarker)).toBe(true);

        ws.close();
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    } finally {
      delete process.env["SAKTI_MOCK_CRASH_INIT_ONCE_FILE"];
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("ACP resilience (Phase 7: resilient agent-switch handoff & budget)", () => {
  it("preserves A's handoff context across a failed first prompt on B after harness switch", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-p7retry-"));
    const failMarker = path.join(dir, "failed-first-prompt");
    process.env["SAKTI_MOCK_FAIL_FIRST_PROMPT_FILE"] = failMarker;
    try {
      const { runtime, scope } = await startTestRuntime(dir, "p7retry");
      const workspaceId = "ws-p7retry-1";
      await seedWorkspace(runtime, workspaceId);

      try {
        const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
        const events = collectEvents(ws);

        // Turn 1 on A (vibe-acp): establishes conversation history.
        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "remember phase 7 context",
        });
        await waitForCondition(
          () => turnEndsOf(events).length >= 1,
          "turn 1 end"
        );
        expect(turnEndsOf(events).at(-1)?.status).toBe("completed");

        // Switch idle to B (antigravity) where the mock harness fails on B's
        // very first prompt after `session/new` persisted B's session id.
        await switchHarness(ws, events, workspaceId, "antigravity");

        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "first prompt on B fails",
        });
        await waitForCondition(
          () => turnEndsOf(events).length >= 2,
          "failed first turn on B"
        );
        expect(turnEndsOf(events).at(-1)?.status).toBe("error");
        expect(fs.existsSync(failMarker)).toBe(true);

        // Retry on B: even though B already opened and persisted a session id
        // before its failed prompt, `handoffPending` prevents dropping A's
        // handoff context and injects it via `_meta.antigravity.systemPrompt.append`.
        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "meta_probe",
        });
        await waitForCondition(
          () => turnEndsOf(events).length >= 3,
          "retry on B end"
        );
        expect(turnEndsOf(events).at(-1)?.status).toBe("completed");
        expect(textOf(events)).toContain("SYSTEM_PROMPT_APPEND:");
        expect(textOf(events)).toContain("remember phase 7 context");

        ws.close();
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    } finally {
      delete process.env["SAKTI_MOCK_FAIL_FIRST_PROMPT_FILE"];
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("resumes A's original session on A -> B -> A and injects only B's delta turns", async () => {
    process.env["SAKTI_MOCK_UNIQUE_SESSIONS"] = "1";
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-aba-"));
    try {
      const { runtime, scope } = await startTestRuntime(dir, "aba");
      const workspaceId = "ws-aba-1";
      await seedWorkspace(runtime, workspaceId);

      try {
        const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
        const events = collectEvents(ws);

        // Turn 1 on A (vibe-acp).
        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "alpha_secret_turn1",
        });
        await waitForCondition(
          () => turnEndsOf(events).length >= 1,
          "A turn 1 end"
        );
        const vibeSaved = await Effect.runPromise(
          runtime.historyStore.getWorkspaceHarnessSession(
            workspaceId,
            "vibe-acp"
          )
        );
        expect(vibeSaved?.harnessSessionId).toMatch(/^mock-vibe-/u);
        expect(vibeSaved?.lastSeenTurnSeq).toBe(1);
        expect(vibeSaved?.handoffPending).toBe(false);

        // Switch A -> B and run a turn on B (antigravity).
        await switchHarness(ws, events, workspaceId, "antigravity");
        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "beta_delta_turn2",
        });
        await waitForCondition(
          () => turnEndsOf(events).length >= 2,
          "B turn 2 end"
        );
        const agySaved = await Effect.runPromise(
          runtime.historyStore.getWorkspaceHarnessSession(
            workspaceId,
            "antigravity"
          )
        );
        expect(agySaved?.harnessSessionId).toMatch(/^mock-agy-/u);

        // Switch B -> A: A must resume its original `mock-vibe-...` session
        // and inject ONLY B's delta turn (`beta_delta_turn2`), not `alpha_secret_turn1`.
        await switchHarness(ws, events, workspaceId, "vibe-acp");
        const returnStartIdx = events.length;
        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "check_delta_echo",
        });
        await waitForCondition(
          () => turnEndsOf(events).length >= 3,
          "A return turn end"
        );
        expect(turnEndsOf(events).at(-1)?.status).toBe("completed");
        const returnText = textOf(events.slice(returnStartIdx));
        expect(returnText).toContain("Previous conversation context");
        expect(returnText).toContain("beta_delta_turn2");
        expect(returnText).not.toContain("alpha_secret_turn1");

        sendCommand(ws, {
          type: "chat.send",
          workspaceId,
          text: "resume_probe",
        });
        await waitForCondition(
          () => turnEndsOf(events).length >= 4,
          "resume_probe end"
        );
        expect(textOf(events)).toContain(
          `RESUMED_SESSION: ${JSON.stringify(vibeSaved?.harnessSessionId)}`
        );

        ws.close();
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    } finally {
      delete process.env["SAKTI_MOCK_UNIQUE_SESSIONS"];
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("upgrades buildHandoffSummary to 48 KB turn-boundary selection, 2000-char tool outputs, and slash-command quoting", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-budget-"));
    try {
      const { runtime, scope } = await startTestRuntime(dir, "budget");
      const workspaceId = "ws-budget-1";
      await seedWorkspace(runtime, workspaceId);

      try {
        // Older turn (~18 KB) that should be dropped whole once total exceeds 48 KB.
        const oldTurn = await Effect.runPromise(
          runtime.historyStore.createTurn(
            workspaceId,
            `OLD_TURN_MARKER ${"A".repeat(17_000)}`
          )
        );
        await Effect.runPromise(
          runtime.historyStore.appendSettledBlock({
            workspaceId,
            turnId: oldTurn.turnId,
            kind: "text",
            payload: { kind: "text", text: "old reply" },
          })
        );
        await Effect.runPromise(
          runtime.historyStore.completeTurn(oldTurn.turnId, "completed")
        );

        // Two large newer turns (~18 KB each => ~36 KB total) plus a turn with
        // slash commands and a 2500-char tool output.
        for (const marker of ["KEEP_TURN_1", "KEEP_TURN_2"]) {
          const turn = await Effect.runPromise(
            runtime.historyStore.createTurn(
              workspaceId,
              `${marker} ${"B".repeat(16_000)}`
            )
          );
          await Effect.runPromise(
            runtime.historyStore.appendSettledBlock({
              workspaceId,
              turnId: turn.turnId,
              kind: "text",
              payload: { kind: "text", text: `${marker}_REPLY` },
            })
          );
          await Effect.runPromise(
            runtime.historyStore.completeTurn(turn.turnId, "completed")
          );
        }

        const slashTurn = await Effect.runPromise(
          runtime.historyStore.createTurn(
            workspaceId,
            "/compact keep decisions; /init check"
          )
        );
        await Effect.runPromise(
          runtime.historyStore.upsertToolBlock(
            workspaceId,
            slashTurn.turnId,
            "tool-big-1",
            {
              kind: "tool_call",
              toolCallId: "tool-big-1",
              title: "cat huge.log",
              toolKind: "read",
              status: "completed",
              output: "Z".repeat(2500),
            }
          )
        );
        await Effect.runPromise(
          runtime.historyStore.appendSettledBlock({
            workspaceId,
            turnId: slashTurn.turnId,
            kind: "text",
            payload: {
              kind: "text",
              text: "Avoid running /clear in /home/user/repo",
            },
          })
        );
        await Effect.runPromise(
          runtime.historyStore.completeTurn(slashTurn.turnId, "completed")
        );

        const summary = await Effect.runPromise(
          runtime.historyStore.buildHandoffSummary(workspaceId, "no-such-turn")
        );
        expect(summary).not.toBeNull();
        const text = summary ?? "";
        // Exceeds legacy 3,000-char limit while staying within the 48 KB cap.
        expect(text.length).toBeGreaterThan(20_000);
        expect(text.length).toBeLessThanOrEqual(48 * 1024);
        // Oldest turn dropped cleanly at turn boundary; newer turns preserved whole.
        expect(text).not.toContain("OLD_TURN_MARKER");
        expect(text).toContain("KEEP_TURN_1");
        expect(text).toContain("KEEP_TURN_2");
        // Tool output truncated to 2000 chars.
        expect(text).toContain("Z".repeat(2000));
        expect(text).not.toContain("Z".repeat(2001));
        expect(text).toContain("...[truncated]");
        // Slash commands escaped with U+2060 while file paths remain readable.
        expect(text).toContain("/\u2060compact keep decisions");
        expect(text).toContain("/\u2060init check");
        expect(text).toContain("/\u2060clear");
        expect(text).toContain("/home/user/repo");
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
