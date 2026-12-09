import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { Effect, Exit, Scope } from "effect";
import { describe, expect, it } from "vite-plus/test";

import type { ServerEvent } from "../protocol.ts";
import { startRuntime } from "../runtime.ts";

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
      await new Promise((resolve) => setTimeout(resolve, 25));
    }
  }
  throw lastError instanceof Error ? lastError : new Error("ws open failed");
};

describe("chat server end-to-end tracer", () => {
  it("streams chat.send → acp.update over WS and persists history for HTTP pagination", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-server-e2e-"));
    const scope = Effect.runSync(Scope.make());

    const runtime = await Effect.runPromise(
      startRuntime({
        dbPath: path.join(dir, "history.sqlite3"),
        harnessScriptPath: HARNESS_SCRIPT_PATH,
        token: "test-token",
      }).pipe(Scope.provide(scope))
    );

    const workspaceId = "ws-plan-1";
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

    try {
      const unauthorized = await fetch(
        `${runtime.httpUrl}/workspaces/${workspaceId}/turns`
      );
      expect(unauthorized.status).toBe(401);

      const health = await fetch(`${runtime.httpUrl}/health?token=test-token`);
      expect(health.ok).toBe(true);

      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);

      const events: ServerEvent[] = [];
      const ended = new Promise<void>((resolve) => {
        ws.addEventListener("message", (message) => {
          const event = JSON.parse(String(message.data)) as ServerEvent;
          events.push(event);
          if (event.type === "turn.end") {
            resolve();
          }
        });
      });

      ws.send(
        JSON.stringify({
          type: "chat.send",
          workspaceId,
          text: "hello world",
        } satisfies {
          type: "chat.send";
          workspaceId: string;
          text: string;
        })
      );
      await waitFor(ended, "turn.end");

      const ack = events.find((event) => event.type === "turn.ack");
      expect(ack).toBeDefined();
      const updates = events.filter((event) => event.type === "acp.update");
      expect(updates.length).toBeGreaterThan(0);
      const textChunks = updates.filter(
        (event) => event.type === "acp.update" && event.payload.kind === "text"
      );
      expect(textChunks.length).toBeGreaterThanOrEqual(2);

      const history = await fetch(
        `${runtime.httpUrl}/workspaces/${workspaceId}/turns?limit=50&token=test-token`
      );
      expect(history.ok).toBe(true);
      const body = (await history.json()) as { turns: unknown };
      const turns = body.turns as {
        id: string;
        seq: number;
        status: string;
        userText: string;
        createdAt: string;
        completedAt: string | null;
        blocks: {
          id: string;
          seq: number;
          kind: string;
          payload: Record<string, unknown>;
          createdAt?: string;
          updatedAt?: string;
        }[];
      }[];
      expect(turns.length).toBe(1);
      expect(turns[0].status).toBe("completed");
      expect(turns[0].userText).toBe("hello world");
      expect(Date.parse(turns[0].createdAt)).toBeGreaterThan(0);
      expect(turns[0].completedAt).not.toBeNull();
      const completedAtMs = Date.parse(turns[0].completedAt ?? "");
      expect(completedAtMs).toBeGreaterThanOrEqual(
        Date.parse(turns[0].createdAt)
      );
      const textBlock = turns[0].blocks
        .filter((block) => block.kind === "text")
        .at(-1);
      expect(textBlock).toBeDefined();
      const textPayload = textBlock?.payload;
      if (textPayload === undefined || textPayload.kind !== "text") {
        throw new Error("agent text block missing");
      }
      expect(textPayload.text).toContain("Echo:");
      expect(textPayload.text).toMatch(/hello world$/);
      const toolBlock = turns[0].blocks.find(
        (block) => block.kind === "tool_call"
      );
      expect(toolBlock).toBeDefined();
      const toolPayload = toolBlock?.payload;
      if (toolPayload === undefined || toolPayload.kind !== "tool_call") {
        throw new Error("tool block missing");
      }
      expect(toolPayload.status).toBe("completed");

      // Second turn, then verify beforeSeq pagination returns only the first.
      const events2: ServerEvent[] = [];
      const ended2 = new Promise<void>((resolve) => {
        ws.addEventListener("message", (message) => {
          const event = JSON.parse(String(message.data)) as ServerEvent;
          events2.push(event);
          if (event.type === "turn.end") {
            resolve();
          }
        });
      });
      ws.send(
        JSON.stringify({
          type: "chat.send",
          workspaceId,
          text: "second prompt",
        })
      );
      await waitFor(ended2, "second turn.end");
      const secondAck = events2.find((event) => event.type === "turn.ack");
      expect(secondAck).toBeDefined();

      const page1 = await fetch(
        `${runtime.httpUrl}/workspaces/${workspaceId}/turns?limit=50&beforeSeq=${secondAck?.seq}&token=test-token`
      );
      const page1Body = (await page1.json()) as {
        turns: { seq: number; userText: string }[];
      };
      expect(page1Body.turns.length).toBe(1);
      expect(page1Body.turns[0].userText).toBe("hello world");

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("replays pending permission requests on workspace.subscribe and resumes on permission.reply", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-server-perm-"));
    const scope = Effect.runSync(Scope.make());

    const runtime = await Effect.runPromise(
      startRuntime({
        dbPath: path.join(dir, "history.sqlite3"),
        harnessScriptPath: HARNESS_SCRIPT_PATH,
        token: "test-token",
      }).pipe(Scope.provide(scope))
    );

    const workspaceId = "ws-perm-1";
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

    try {
      const ws1 = await openWs(`${runtime.wsUrl}?token=test-token`);

      let initialPermissionId = "";
      const gotPermission = new Promise<{
        blockId: string;
        title: string;
      }>((resolve) => {
        ws1.addEventListener("message", (message) => {
          const event = JSON.parse(String(message.data)) as ServerEvent;
          if (
            event.type === "acp.update" &&
            event.payload.kind === "permission"
          ) {
            initialPermissionId = event.blockId;
            resolve({
              blockId: event.blockId,
              title: event.payload.title,
            });
          }
        });
      });

      ws1.send(
        JSON.stringify({
          type: "chat.send",
          workspaceId,
          text: "needs_permission",
        })
      );

      const firstPerm = await waitFor(gotPermission, "initial permission");
      expect(firstPerm.title).toBe("Running ls");

      // Simulate reconnect / page refresh with a second WS subscribing to the workspace.
      const ws2 = await openWs(`${runtime.wsUrl}?token=test-token`);

      const replayedEvents: ServerEvent[] = [];
      const gotReplayAndEnd = new Promise<void>((resolve) => {
        let sawReplayPerm = false;
        let sawNeedsApproval = false;
        ws2.addEventListener("message", (message) => {
          const event = JSON.parse(String(message.data)) as ServerEvent;
          replayedEvents.push(event);
          if (
            event.type === "acp.update" &&
            event.payload.kind === "permission" &&
            event.blockId === initialPermissionId
          ) {
            sawReplayPerm = true;
            expect(event.payload.title).toBe("Running ls");
          }
          if (
            event.type === "workspace.status" &&
            event.status === "needs_approval"
          ) {
            sawNeedsApproval = true;
          }
          if (sawReplayPerm && sawNeedsApproval) {
            ws2.send(
              JSON.stringify({
                type: "permission.reply",
                permissionId: initialPermissionId,
                optionId: "allow_once",
              })
            );
          }
          if (event.type === "turn.end" && event.status === "completed") {
            resolve();
          }
        });
      });

      ws2.send(
        JSON.stringify({
          type: "workspace.subscribe",
          workspaceId,
        })
      );

      await waitFor(gotReplayAndEnd, "replayed permission + turn.end");
      expect(
        replayedEvents.some(
          (e) =>
            e.type === "acp.update" &&
            e.payload.kind === "permission" &&
            e.blockId === initialPermissionId
        )
      ).toBe(true);

      ws1.close();
      ws2.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("splits text blocks across tool calls into distinct blockIds and seqs", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-server-split-"));
    const scope = Effect.runSync(Scope.make());

    const runtime = await Effect.runPromise(
      startRuntime({
        dbPath: path.join(dir, "history.sqlite3"),
        harnessScriptPath: HARNESS_SCRIPT_PATH,
        token: "test-token",
      }).pipe(Scope.provide(scope))
    );

    const workspaceId = "ws-split-1";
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

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);

      const events: ServerEvent[] = [];
      const ended = new Promise<void>((resolve) => {
        ws.addEventListener("message", (message) => {
          const event = JSON.parse(String(message.data)) as ServerEvent;
          events.push(event);
          if (event.type === "turn.end") {
            resolve();
          }
        });
      });

      ws.send(
        JSON.stringify({
          type: "chat.send",
          workspaceId,
          text: "multi_step",
        })
      );
      await waitFor(ended, "multi_step turn.end");

      const textUpdates = events.filter(
        (e): e is Extract<ServerEvent, { type: "acp.update" }> =>
          e.type === "acp.update" &&
          e.payload.kind === "text" &&
          e.settled !== true
      );
      expect(textUpdates).toHaveLength(3);
      const uniqueBlockIds = new Set(textUpdates.map((e) => e.blockId));
      expect(uniqueBlockIds.size).toBe(3);

      // Closing an open text block when the next block kind starts broadcasts a
      // settled event for that block, so live clients end mid-turn UI (e.g. the
      // streaming caret) without waiting for the next part or turn end.
      const settledTexts = events.filter(
        (e): e is Extract<ServerEvent, { type: "acp.update" }> =>
          e.type === "acp.update" &&
          e.payload.kind === "text" &&
          e.settled === true &&
          e.payload.text === ""
      );
      expect(settledTexts).toHaveLength(2);
      expect(
        settledTexts.every((e) => uniqueBlockIds.has(e.blockId))
      ).toBe(true);

      const history = await fetch(
        `${runtime.httpUrl}/workspaces/${workspaceId}/turns?limit=50&token=test-token`
      );
      const body = (await history.json()) as {
        turns: {
          blocks: {
            kind: string;
            payload: { kind: string; text?: string };
          }[];
        }[];
      };
      const assistantTexts = body.turns[0].blocks
        .slice(1)
        .filter((b) => b.payload.kind === "text")
        .map((b) => b.payload.text);
      expect(assistantTexts).toEqual([
        "Sure, running tools.",
        "First check passed.",
        "Final summary.",
      ]);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("persists harnessSessionId, loads via session/load with replay suppressed, and falls back to SQLite handoff", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-server-resume-"));
    const dbPath = path.join(dir, "history.sqlite3");
    const workspaceId = "ws-resume-1";

    try {
      // First runtime run: opens fresh session/new and persists harnessSessionId.
      const scope1 = Effect.runSync(Scope.make());
      const rt1 = await Effect.runPromise(
        startRuntime({
          dbPath,
          harnessScriptPath: HARNESS_SCRIPT_PATH,
          token: "test-token",
        }).pipe(Scope.provide(scope1))
      );
      await Effect.runPromise(
        rt1.historyStore.seedWorkspace({
          projectId: "project-1",
          projectName: "Sakti Code",
          projectRootPath: "/tmp/sakti",
          workspaceId,
          workspaceKind: "plan",
          workspaceName: "Plan",
        })
      );

      const ws1 = await openWs(`${rt1.wsUrl}?token=test-token`);
      const ended1 = new Promise<void>((resolve) => {
        ws1.addEventListener("message", (m) => {
          const ev = JSON.parse(String(m.data)) as ServerEvent;
          if (ev.type === "turn.end") {
            resolve();
          }
        });
      });
      ws1.send(
        JSON.stringify({
          type: "chat.send",
          workspaceId,
          text: "remember secret alpha",
        })
      );
      await waitFor(ended1, "first runtime turn.end");
      ws1.close();

      const savedSession = await Effect.runPromise(
        rt1.historyStore.getWorkspaceSession(workspaceId)
      );
      expect(savedSession?.harnessSessionId).toBe("mock-session-1");
      await Effect.runPromise(Scope.close(scope1, Exit.void));

      // Second runtime run: resumes via session/load and suppresses REPLAYED_OLD_TEXT.
      const scope2 = Effect.runSync(Scope.make());
      const rt2 = await Effect.runPromise(
        startRuntime({
          dbPath,
          harnessScriptPath: HARNESS_SCRIPT_PATH,
          token: "test-token",
        }).pipe(Scope.provide(scope2))
      );
      const ws2 = await openWs(`${rt2.wsUrl}?token=test-token`);
      const events2: ServerEvent[] = [];
      const ended2 = new Promise<void>((resolve) => {
        ws2.addEventListener("message", (m) => {
          const ev = JSON.parse(String(m.data)) as ServerEvent;
          events2.push(ev);
          if (ev.type === "turn.end") {
            resolve();
          }
        });
      });
      ws2.send(
        JSON.stringify({
          type: "chat.send",
          workspaceId,
          text: "continue please",
        })
      );
      await waitFor(ended2, "resumed turn.end");
      ws2.close();

      const resumedText = events2
        .flatMap((e) =>
          e.type === "acp.update" && e.payload.kind === "text"
            ? [e.payload.text]
            : []
        )
        .join("");
      expect(resumedText).toContain("Echo:");
      expect(resumedText).toMatch(/continue please$/);
      expect(resumedText).not.toContain("REPLAYED_OLD_TEXT");
      await Effect.runPromise(Scope.close(scope2, Exit.void));

      // Third runtime run with expired sessionId: falls back to session/new + SQLite handoff.
      const scope3 = Effect.runSync(Scope.make());
      const rt3 = await Effect.runPromise(
        startRuntime({
          dbPath,
          harnessScriptPath: HARNESS_SCRIPT_PATH,
          token: "test-token",
        }).pipe(Scope.provide(scope3))
      );
      await Effect.runPromise(
        rt3.historyStore.setWorkspaceSession({
          workspaceId,
          harnessId: "vibe-acp",
          harnessSessionId: "missing-session",
        })
      );

      const ws3 = await openWs(`${rt3.wsUrl}?token=test-token`);
      const events3: ServerEvent[] = [];
      const ended3 = new Promise<void>((resolve) => {
        ws3.addEventListener("message", (m) => {
          const ev = JSON.parse(String(m.data)) as ServerEvent;
          events3.push(ev);
          if (ev.type === "turn.end") {
            resolve();
          }
        });
      });
      ws3.send(
        JSON.stringify({
          type: "chat.send",
          workspaceId,
          text: "retry now",
        })
      );
      await waitFor(ended3, "fallback handoff turn.end");
      ws3.close();

      const handoffText = events3
        .flatMap((e) =>
          e.type === "acp.update" && e.payload.kind === "text"
            ? [e.payload.text]
            : []
        )
        .join("");
      expect(handoffText).toContain("remember secret alpha");
      expect(handoffText).toContain("retry now");

      const updatedSession = await Effect.runPromise(
        rt3.historyStore.getWorkspaceSession(workspaceId)
      );
      expect(updatedSession?.harnessSessionId).toBe("mock-session-1");
      await Effect.runPromise(Scope.close(scope3, Exit.void));
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
