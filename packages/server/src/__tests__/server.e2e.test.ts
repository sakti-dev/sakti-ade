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

const waitForOpen = (ws: WebSocket): Promise<void> =>
  new Promise((resolve, reject) => {
    ws.addEventListener("open", () => resolve(), { once: true });
    ws.addEventListener("error", () => reject(new Error("ws open failed")), {
      once: true,
    });
  });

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

      const ws = new WebSocket(`${runtime.wsUrl}?token=test-token`);
      await waitForOpen(ws);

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
      expect(textPayload.text).toBe("Echo: hello world");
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
      const ws1 = new WebSocket(`${runtime.wsUrl}?token=test-token`);
      await waitForOpen(ws1);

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
      const ws2 = new WebSocket(`${runtime.wsUrl}?token=test-token`);
      await waitForOpen(ws2);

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
      const ws = new WebSocket(`${runtime.wsUrl}?token=test-token`);
      await waitForOpen(ws);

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
          e.type === "acp.update" && e.payload.kind === "text"
      );
      expect(textUpdates).toHaveLength(3);
      const uniqueBlockIds = new Set(textUpdates.map((e) => e.blockId));
      expect(uniqueBlockIds.size).toBe(3);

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
});
