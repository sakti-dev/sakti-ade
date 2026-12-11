import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { Effect, Exit, Scope } from "effect";
import { describe, expect, it } from "vite-plus/test";

import type { ServerEvent } from "../protocol.ts";
import { startRuntime } from "../runtime.ts";
import type { RuntimeHandle } from "../runtime.ts";

const HARNESS_SCRIPT_PATH = path.resolve(import.meta.dirname, "../harness/mock-acp-harness.ts");

const waitFor = async <T>(promise: Promise<T>, label: string, timeoutMs = 10_000): Promise<T> => {
  let timer: NodeJS.Timeout | undefined;
  try {
    return await Promise.race([
      promise,
      new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error(`timed out waiting for ${label}`)), timeoutMs);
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
  timeoutMs = 10_000,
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
    timeoutMs,
  );

const openWs = async (url: string): Promise<WebSocket> => {
  let lastError: unknown;
  for (let attempt = 0; attempt < 15; attempt += 1) {
    try {
      const ws = new WebSocket(url);
      await new Promise<void>((resolve, reject) => {
        ws.addEventListener("open", () => resolve(), { once: true });
        ws.addEventListener("error", () => reject(new Error("ws open failed")), {
          once: true,
        });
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

const startTestRuntime = async (dir: string, label: string): Promise<RuntimeAndScope> => {
  const scope = Effect.runSync(Scope.make());
  const runtime = await Effect.runPromise(
    startRuntime({
      dbPath: path.join(dir, `${label}.sqlite3`),
      harnessScriptPath: HARNESS_SCRIPT_PATH,
      token: "test-token",
    }).pipe(Scope.provide(scope)),
  );
  return { runtime, scope };
};

const seedWorkspace = async (
  runtime: RuntimeHandle,
  workspaceId: string,
  options: {
    readonly kind?: "plan" | "mission" | "worker";
    readonly parentWorkspaceId?: string;
  } = {}
): Promise<void> => {
  await Effect.runPromise(
    runtime.historyStore.seedWorkspace({
      parentWorkspaceId: options.parentWorkspaceId,
      projectId: "project-1",
      projectName: "Sakti Code",
      projectRootPath: "/tmp/sakti",
      workspaceId,
      workspaceKind: options.kind ?? "plan",
      workspaceName: "Plan",
    }),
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
        e.type === "acp.update" && e.payload.kind === "text",
    )
    .map((e) => (e.payload as { kind: "text"; text: string }).text)
    .join("");

const lastQueueOf = (
  events: readonly ServerEvent[],
): Extract<ServerEvent, { type: "queue.updated" }> | undefined => {
  const isQueueUpdated = (e: ServerEvent): e is Extract<ServerEvent, { type: "queue.updated" }> =>
    e.type === "queue.updated";
  return events.filter(isQueueUpdated).at(-1);
};

const turnEndsOf = (events: readonly ServerEvent[]): Extract<ServerEvent, { type: "turn.end" }>[] =>
  events.filter((e): e is Extract<ServerEvent, { type: "turn.end" }> => e.type === "turn.end");

describe("chat server queue / steer / cancel / resume", () => {
  it("persists chat.queue while streaming, replays it on subscribe, and auto-drains head on completed turns", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-queue-"));
    const { runtime, scope } = await startTestRuntime(dir, "queue");
    const workspaceId = "ws-queue-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      sendCommand(ws, { type: "chat.send", workspaceId, text: "slow_prompt" });
      await waitForCondition(() => events.some((e) => e.type === "turn.ack"), "turn.ack");

      // Queue two follow-ups while the turn is streaming.
      sendCommand(ws, {
        type: "chat.queue",
        workspaceId,
        text: "follow-up one",
      });
      await waitForCondition(() => {
        const queue = lastQueueOf(events);
        return queue !== undefined && queue.messages.length === 1;
      }, "queue.updated with 1 message");
      sendCommand(ws, {
        type: "chat.queue",
        workspaceId,
        text: "follow-up two",
      });
      await waitForCondition(() => {
        const queue = lastQueueOf(events);
        return queue !== undefined && queue.messages.length === 2;
      }, "queue.updated with 2 messages");

      // Reconnect: workspace.subscribe replays the durable queue.
      const ws2 = await openWs(`${runtime.wsUrl}?token=test-token`);
      const replayed = collectEvents(ws2);
      sendCommand(ws2, { type: "workspace.subscribe", workspaceId });
      await waitForCondition(() => {
        const queue = replayed.find(
          (e): e is Extract<ServerEvent, { type: "queue.updated" }> => e.type === "queue.updated",
        );
        return queue !== undefined && queue.messages.length === 2;
      }, "queue replay on subscribe");
      const replayedQueue = replayed.find(
        (e): e is Extract<ServerEvent, { type: "queue.updated" }> => e.type === "queue.updated",
      );
      expect(replayedQueue?.messages.map((m) => m.text)).toEqual([
        "follow-up one",
        "follow-up two",
      ]);
      expect(replayedQueue?.messages[0]?.position).toBe(1);
      ws2.close();

      // Auto-drain: only on "completed" turns, head first, one at a time.
      await waitForCondition(
        () => (lastQueueOf(events)?.messages.length ?? 0) === 0 && turnEndsOf(events).length >= 3,
        "queue drained after completed turns",
        15_000,
      );

      const history = await fetch(
        `${runtime.httpUrl}/workspaces/${workspaceId}/turns?limit=50&token=test-token`,
      );
      const body = (await history.json()) as {
        turns: { userText: string; status: string }[];
      };
      expect(body.turns.map((t) => t.userText)).toEqual([
        "slow_prompt",
        "follow-up one",
        "follow-up two",
      ]);
      expect(body.turns.every((t) => t.status === "completed")).toBe(true);
      expect(textOf(events)).toContain("Echo: follow-up one");

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("chat.cancel settles the turn as cancelled over ACP session/cancel and keeps the subprocess warm", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-cancel-"));
    const { runtime, scope } = await startTestRuntime(dir, "cancel");
    const workspaceId = "ws-cancel-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "wait-for-cancel please",
      });
      await waitForCondition(
        () =>
          events.some(
            (e) =>
              e.type === "acp.update" &&
              e.payload.kind === "text" &&
              (e.payload as { text: string }).text.includes("working until"),
          ),
        "streaming text before cancel",
      );

      sendCommand(ws, { type: "chat.cancel", workspaceId });
      await waitForCondition(() => turnEndsOf(events).length >= 1, "turn.end after cancel");
      const [end] = turnEndsOf(events);
      expect(end?.status).toBe("cancelled");
      expect(
        events.some(
          (e) =>
            e.type === "workspace.status" && e.workspaceId === workspaceId && e.status === "idle",
        ),
      ).toBe(true);

      // The warm subprocess survives: the mock's in-process prompt counter
      // continues (count-2), proving no recycle happened.
      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "count-prompts",
      });
      await waitForCondition(() => turnEndsOf(events).length >= 2, "second turn end");
      expect(textOf(events)).toContain("count-2");

      const history = await fetch(
        `${runtime.httpUrl}/workspaces/${workspaceId}/turns?limit=50&token=test-token`,
      );
      const body = (await history.json()) as {
        turns: { status: string; userText: string }[];
      };
      expect(body.turns.map((t) => t.status)).toEqual(["cancelled", "completed"]);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("recycles the harness subprocess when session/prompt fails to unwind within the cancel timeout", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-recycle-"));
    const scope = Effect.runSync(Scope.make());
    const runtime = await Effect.runPromise(
      startRuntime({
        dbPath: path.join(dir, "recycle.sqlite3"),
        harnessScriptPath: HARNESS_SCRIPT_PATH,
        token: "test-token",
        cancelUnwindTimeoutMs: 200,
      }).pipe(Scope.provide(scope)),
    );
    const workspaceId = "ws-recycle-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      sendCommand(ws, { type: "chat.send", workspaceId, text: "hang please" });
      await waitForCondition(
        () => events.some((e) => e.type === "turn.ack"),
        "turn.ack for hang prompt",
      );

      sendCommand(ws, { type: "chat.cancel", workspaceId });
      await waitForCondition(() => turnEndsOf(events).length >= 1, "turn.end after cancel");
      const [cancelledEnd] = turnEndsOf(events);
      expect(cancelledEnd?.status).toBe("cancelled");

      // Allow the watchdog (200ms) to fire, then verify the next turn runs on
      // a fresh subprocess: the mock's counter restarted at count-1.
      await new Promise((resolve) => {
        setTimeout(resolve, 500);
      });
      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "count-prompts",
      });
      await waitForCondition(() => turnEndsOf(events).length >= 2, "post-recycle turn end");
      expect(textOf(events)).toContain("count-1");

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("chat.steer cancels the active turn and immediately runs the head queued message", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-steer-"));
    const { runtime, scope } = await startTestRuntime(dir, "steer");
    const workspaceId = "ws-steer-1";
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
        () =>
          events.some(
            (e) =>
              e.type === "acp.update" &&
              e.payload.kind === "text" &&
              (e.payload as { text: string }).text.includes("working until"),
          ),
        "streaming text before steer",
      );

      sendCommand(ws, { type: "chat.queue", workspaceId, text: "steer me" });
      sendCommand(ws, { type: "chat.steer", workspaceId });

      await waitForCondition(() => turnEndsOf(events).length >= 2, "steered turn end");

      const ends = turnEndsOf(events);
      expect(ends[0]?.status).toBe("cancelled");
      expect(ends[1]?.status).toBe("completed");
      // The steered text ran as its own turn immediately after the unwind.
      expect(textOf(events)).toContain("Echo: steer me");

      const history = await fetch(
        `${runtime.httpUrl}/workspaces/${workspaceId}/turns?limit=50&token=test-token`,
      );
      const body = (await history.json()) as {
        turns: { userText: string; status: string }[];
      };
      expect(body.turns.map((t) => [t.userText, t.status])).toEqual([
        ["wait-for-cancel steer me instead", "cancelled"],
        ["steer me", "completed"],
      ]);
      // Queue drained by the steer.
      expect(lastQueueOf(events)?.messages).toEqual([]);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("supports chat.queueEdit and chat.queueDelete with position reseating", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-qedit-"));
    const { runtime, scope } = await startTestRuntime(dir, "qedit");
    const workspaceId = "ws-qedit-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      // Hold a live turn open so queued messages persist in the durable
      // queue instead of running immediately (idle workspaces start turns).
      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "wait-for-cancel hold the queue",
      });
      await waitForCondition(
        () =>
          events.some(
            (e) =>
              e.type === "acp.update" &&
              e.payload.kind === "text" &&
              (e.payload as { text: string }).text.includes("working until"),
          ),
        "streaming text before queueing",
      );

      sendCommand(ws, { type: "chat.queue", workspaceId, text: "first draft" });
      sendCommand(ws, { type: "chat.queue", workspaceId, text: "doomed" });
      await waitForCondition(() => {
        const queue = lastQueueOf(events);
        return queue !== undefined && queue.messages.length === 2;
      }, "two queued messages");
      const queueAfterEnqueue = lastQueueOf(events);
      const firstId = queueAfterEnqueue?.messages[0]?.id ?? "";
      const secondId = queueAfterEnqueue?.messages[1]?.id ?? "";

      sendCommand(ws, {
        type: "chat.queueEdit",
        messageId: firstId,
        text: "edited message",
      });
      sendCommand(ws, { type: "chat.queueDelete", messageId: secondId });
      await waitForCondition(() => {
        const queue = lastQueueOf(events);
        return (
          queue !== undefined &&
          queue.messages.length === 1 &&
          queue.messages[0]?.text === "edited message"
        );
      }, "queue updated after edit + delete");
      expect(lastQueueOf(events)?.messages[0]?.position).toBe(1);

      // Cancel pauses auto-drain, leaving the workspace idle with the edited
      // message still queued.
      sendCommand(ws, { type: "chat.cancel", workspaceId });
      await waitForCondition(() => turnEndsOf(events).length >= 1, "cancelled turn before steer");
      expect(turnEndsOf(events)[0]?.status).toBe("cancelled");
      expect(lastQueueOf(events)?.messages.map((m) => m.text)).toEqual(["edited message"]);

      // Steer pops the head and runs it immediately (workspace is idle).
      sendCommand(ws, { type: "chat.steer", workspaceId });
      await waitForCondition(
        () => turnEndsOf(events).length >= 2,
        "steered turn on idle workspace",
      );
      expect(turnEndsOf(events)[1]?.status).toBe("completed");
      expect(textOf(events)).toContain("Echo: edited message");

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("emits interrupted.summary on connect and workspace.resume reopens interrupted workspaces in parallel", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-resume-"));
    const { runtime, scope } = await startTestRuntime(dir, "resume");
    const workspaceA = "ws-resume-a";
    const workspaceB = "ws-resume-b";
    await seedWorkspace(runtime, workspaceA);
    await seedWorkspace(runtime, workspaceB);

    try {
      // Crash aftermath: a previous process died mid-turn, leaving streaming
      // turns that the next boot marks interrupted (markInterruptedTurns).
      const turnA = await Effect.runPromise(
        runtime.historyStore.createTurn(workspaceA, "original hung request"),
      );
      const turnB = await Effect.runPromise(
        runtime.historyStore.createTurn(workspaceB, "second hung request"),
      );
      await Effect.runPromise(runtime.historyStore.completeTurn(turnA.turnId, "interrupted"));
      await Effect.runPromise(runtime.historyStore.completeTurn(turnB.turnId, "interrupted"));

      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      const summary = await waitFor(
        new Promise<Extract<ServerEvent, { type: "interrupted.summary" }>>((resolve) => {
          const interval = setInterval(() => {
            const found = events.find(
              (e): e is Extract<ServerEvent, { type: "interrupted.summary" }> =>
                e.type === "interrupted.summary",
            );
            if (found !== undefined) {
              clearInterval(interval);
              resolve(found);
            }
          }, 10);
        }),
        "interrupted.summary on connect",
      );
      const resumedWorkspaceIds = summary.workspaces.map((w) => w.workspaceId);
      expect(resumedWorkspaceIds).toHaveLength(2);
      expect(resumedWorkspaceIds).toContain(workspaceA);
      expect(resumedWorkspaceIds).toContain(workspaceB);
      expect(summary.workspaces[0]).toMatchObject({
        userText: "original hung request",
      });

      // Resume All: both workspaces reopen (session/load or session/new +
      // SQLite handoff) and run compact continuation prompts in parallel.
      sendCommand(ws, { type: "workspace.resume" });
      await waitForCondition(
        () => turnEndsOf(events).length >= 2,
        "both resumed turns end",
        15_000,
      );
      expect(turnEndsOf(events).every((e) => e.status === "completed")).toBe(true);

      const resumedA = textOf(
        events.filter((e) => e.type === "acp.update" && e.workspaceId === workspaceA),
      );
      expect(resumedA).toContain("interrupted by an application restart");
      expect(resumedA).toContain("original hung request");

      // The summary clears (empty snapshot) after a successful resume.
      const summaries = events.filter(
        (e): e is Extract<ServerEvent, { type: "interrupted.summary" }> =>
          e.type === "interrupted.summary",
      );
      expect(summaries.at(-1)?.workspaces).toEqual([]);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("workspace.resume settles stale worker turns so Resume All stops re-arming", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-resume-worker-"));
    const { runtime, scope } = await startTestRuntime(dir, "resume-worker");
    const missionId = "ws-resume-mission";
    const workerId = "ws-resume-mission:w:alpha:1";
    await seedWorkspace(runtime, missionId, { kind: "mission" });
    await seedWorkspace(runtime, workerId, {
      kind: "worker",
      parentWorkspaceId: missionId,
    });

    try {
      // Crash aftermath: the dead worker's last turn is `interrupted`; the
      // owning Mission has no turn of its own.
      const workerTurn = await Effect.runPromise(
        runtime.historyStore.createTurn(workerId, "worker slice prompt"),
      );
      await Effect.runPromise(
        runtime.historyStore.completeTurn(workerTurn.turnId, "interrupted")
      );

      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      const connectSummary = await waitFor(
        new Promise<Extract<ServerEvent, { type: "interrupted.summary" }>>((resolve) => {
          const interval = setInterval(() => {
            const found = events.find(
              (e): e is Extract<ServerEvent, { type: "interrupted.summary" }> =>
                e.type === "interrupted.summary",
            );
            if (found !== undefined) {
              clearInterval(interval);
              resolve(found);
            }
          }, 10);
        }),
        "interrupted.summary on connect",
      );
      expect(connectSummary.workspaces.map((w) => w.workspaceId)).toEqual([workerId]);

      // Resume All: the worker session is dead, so its parent Mission run is
      // revived instead and the stale worker turn must be settled — otherwise
      // the post-resume summary re-broadcasts it and the toast re-arms on
      // every click.
      sendCommand(ws, { type: "workspace.resume" });
      await waitForCondition(
        () => {
          const summaries = events.filter(
            (e): e is Extract<ServerEvent, { type: "interrupted.summary" }> =>
              e.type === "interrupted.summary",
          );
          return summaries.length >= 2;
        },
        "post-resume interrupted.summary",
        15_000,
      );
      const summaries = events.filter(
        (e): e is Extract<ServerEvent, { type: "interrupted.summary" }> =>
          e.type === "interrupted.summary",
      );
      expect(summaries.at(-1)?.workspaces).toEqual([]);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("runs a chat.send immediately after chat.cancel cleanly, without interleaving prompts on the hung harness", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-cancel-send-"));
    const scope = Effect.runSync(Scope.make());
    const runtime = await Effect.runPromise(
      startRuntime({
        dbPath: path.join(dir, "cancel-send.sqlite3"),
        harnessScriptPath: HARNESS_SCRIPT_PATH,
        token: "test-token",
        cancelUnwindTimeoutMs: 200,
      }).pipe(Scope.provide(scope)),
    );
    const workspaceId = "ws-cancel-send-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      sendCommand(ws, { type: "chat.send", workspaceId, text: "hang please" });
      await waitForCondition(
        () => events.some((e) => e.type === "turn.ack"),
        "turn.ack for hang prompt",
      );

      // Stop, then re-send before the cancelled session/prompt unwinds (it
      // never does: the mock hangs). The new turn must not interleave its
      // prompt with the hung one or trip the old cancel watchdog.
      sendCommand(ws, { type: "chat.cancel", workspaceId });
      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "count-prompts",
      });

      await waitForCondition(() => turnEndsOf(events).length >= 2, "replacement turn end", 15_000);
      expect(turnEndsOf(events).map((e) => e.status)).toEqual(["cancelled", "completed"]);
      expect(events.some((e) => e.type === "server.error")).toBe(false);
      // The hung subprocess was recycled, so the replacement turn ran on a
      // fresh one (its prompt counter restarted at count-1) instead of
      // queueing behind the hung session/prompt (which would print count-2).
      expect(textOf(events)).toContain("count-1");

      const history = await fetch(
        `${runtime.httpUrl}/workspaces/${workspaceId}/turns?limit=50&token=test-token`,
      );
      const body = (await history.json()) as {
        turns: { status: string; userText: string }[];
      };
      expect(body.turns.map((t) => [t.userText, t.status])).toEqual([
        ["hang please", "cancelled"],
        ["count-prompts", "completed"],
      ]);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("chat.queue on an idle workspace starts the turn immediately instead of stranding the message", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-queue-idle-"));
    const { runtime, scope } = await startTestRuntime(dir, "queue-idle");
    const workspaceId = "ws-queue-idle-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      sendCommand(ws, {
        type: "chat.queue",
        workspaceId,
        text: "queued while idle",
      });
      await waitForCondition(() => turnEndsOf(events).length >= 1, "turn started from idle queue");
      expect(turnEndsOf(events)[0]?.status).toBe("completed");
      expect(textOf(events)).toContain("Echo:");
      expect(textOf(events)).toContain("Current user message:\nqueued while idle");

      const history = await fetch(
        `${runtime.httpUrl}/workspaces/${workspaceId}/turns?limit=50&token=test-token`,
      );
      const body = (await history.json()) as {
        turns: { status: string; userText: string }[];
      };
      expect(body.turns.map((t) => [t.userText, t.status])).toEqual([
        ["queued while idle", "completed"],
      ]);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
