import { Effect } from "effect";
import { describe, expect, it, vi } from "vite-plus/test";
import {
  createVibeAcpAdapter,
  VibeAcpError,
  type VibeAcpTransport,
} from "../harness/vibe-acp-adapter";

describe("vibe-acp-adapter", () => {
  it("lazy-spawns on demand, falls back from expired session/load to session/new with handoff, and tears down on archive", async () => {
    const calls: { method: string; params: unknown }[] = [];
    const spawn = vi.fn(() => Effect.void);
    const teardown = vi.fn(() => Effect.void);

    const transport: VibeAcpTransport = {
      spawn,
      teardown,
      request: (workspaceId, method, params) => {
        calls.push({ method, params });
        if (method === "session/load") {
          return Effect.fail(new VibeAcpError({ message: "session expired" }));
        }
        if (method === "session/new") {
          return Effect.succeed({ sessionId: `new-${workspaceId}` }) as never;
        }
        return Effect.succeed({ stopReason: "end_turn" }) as never;
      },
    };

    const adapter = createVibeAcpAdapter({ transport });
    expect(spawn).not.toHaveBeenCalled();

    const session = await Effect.runPromise(
      adapter.ensureSession("ws-1", "expired-id", "compact SQLite handoff"),
    );

    expect(spawn).toHaveBeenCalledTimes(1);
    expect(session.sessionId).toBe("new-ws-1");
    expect(calls.map((c) => c.method)).toEqual(["initialize", "session/load", "session/new"]);
    expect(calls[2]?.params).toEqual({
      handoff: "compact SQLite handoff",
      workspaceId: "ws-1",
    });

    await Effect.runPromise(adapter.archiveWorkspace("ws-1"));
    expect(teardown).toHaveBeenCalledWith("ws-1");
    expect(adapter.getActiveSession("ws-1")).toBeUndefined();
  });

  it("retries unexpected subprocess crashes with bounded Schedule before succeeding", async () => {
    let promptAttempts = 0;
    const transport: VibeAcpTransport = {
      spawn: () => Effect.void,
      teardown: () => Effect.void,
      request: (_workspaceId, method) => {
        if (method === "session/new") {
          return Effect.succeed({ sessionId: "s-1" }) as never;
        }
        if (method === "session/prompt") {
          promptAttempts += 1;
          if (promptAttempts < 3) {
            return Effect.fail(new VibeAcpError({ message: "subprocess crashed" }));
          }
          return Effect.succeed({ stopReason: "end_turn" }) as never;
        }
        return Effect.succeed({}) as never;
      },
    };

    const adapter = createVibeAcpAdapter({ maxCrashRetries: 2, transport });
    const result = await Effect.runPromise(adapter.prompt("ws-1", "hello"));

    expect(promptAttempts).toBe(3);
    expect(result.stopReason).toBe("end_turn");
  });

  it("supports session/cancel and session/request_permission", async () => {
    const calls: string[] = [];
    const transport: VibeAcpTransport = {
      spawn: () => Effect.void,
      teardown: () => Effect.void,
      request: (_workspaceId, method) => {
        calls.push(method);
        if (method === "session/new") {
          return Effect.succeed({ sessionId: "s-1" }) as never;
        }
        return Effect.succeed({}) as never;
      },
    };

    const adapter = createVibeAcpAdapter({ transport });
    await Effect.runPromise(adapter.ensureSession("ws-1"));
    await Effect.runPromise(adapter.cancel("ws-1"));
    await Effect.runPromise(adapter.replyPermission("ws-1", "perm-1", "allow"));

    expect(calls).toContain("session/cancel");
    expect(calls).toContain("session/request_permission");
  });
});
