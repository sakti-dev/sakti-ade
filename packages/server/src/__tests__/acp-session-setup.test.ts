import { Effect } from "effect";
import { describe, expect, it } from "vite-plus/test";

import { setupAcpSession } from "../harness/acp-session-setup.ts";

describe("setupAcpSession", () => {
  it("opens a fresh session via session/new when no savedSessionId exists", async () => {
    const calls: { method: string; params: unknown }[] = [];
    const result = await Effect.runPromise(
      setupAcpSession({
        cwd: "/repo",
        savedSessionId: null,
        errorMessage: (e: Error) => e.message,
        request: (method, params) =>
          Effect.sync(() => {
            calls.push({ method, params });
            if (method === "initialize") {
              return { agentCapabilities: { loadSession: true } };
            }
            return { sessionId: "new-session-1" };
          }),
      })
    );

    expect(result).toEqual({
      kind: "new",
      sessionId: "new-session-1",
      cwd: "/repo",
      replacedPreviousSession: false,
    });
    expect(calls.map((c) => c.method)).toEqual(["initialize", "session/new"]);
  });

  it("loads savedSessionId via session/load while toggling attach suppression", async () => {
    const calls: { method: string; params: unknown }[] = [];
    const attachEvents: boolean[] = [];

    const result = await Effect.runPromise(
      setupAcpSession({
        cwd: "/repo",
        savedSessionId: "saved-1",
        errorMessage: (e: Error) => e.message,
        onAttachChange: (attaching) => {
          attachEvents.push(attaching);
        },
        request: (method, params) =>
          Effect.sync(() => {
            calls.push({ method, params });
            if (method === "initialize") {
              return { agentCapabilities: { loadSession: true } };
            }
            return {};
          }),
      })
    );

    expect(result).toEqual({
      kind: "load",
      sessionId: "saved-1",
      cwd: "/repo",
    });
    expect(attachEvents).toEqual([true, false]);
    expect(calls).toEqual([
      {
        method: "initialize",
        params: {
          protocolVersion: 1,
          clientInfo: { name: "sakti-code", version: "0.1.0" },
        },
      },
      {
        method: "session/load",
        params: { sessionId: "saved-1", cwd: "/repo", mcpServers: [] },
      },
    ]);
  });

  it("retries session/load in listed cwd when agent moved the session", async () => {
    const calls: { method: string; params: unknown }[] = [];

    const result = await Effect.runPromise(
      setupAcpSession({
        cwd: "/repo",
        savedSessionId: "moved-1",
        errorMessage: (e: Error) => e.message,
        request: (method, params) => {
          calls.push({ method, params });
          if (method === "initialize") {
            return Effect.succeed({
              agentCapabilities: {
                loadSession: true,
                sessionCapabilities: { list: {} },
              },
            });
          }
          if (method === "session/load") {
            const p = params as { cwd?: string };
            if (p.cwd !== "/repo/apps/desktop") {
              return Effect.fail(new Error("wrong cwd"));
            }
            return Effect.succeed({});
          }
          if (method === "session/list") {
            return Effect.succeed({
              sessions: [{ sessionId: "moved-1", cwd: "/repo/apps/desktop" }],
            });
          }
          return Effect.fail(new Error(`unexpected ${method}`));
        },
      })
    );

    expect(result).toEqual({
      kind: "load",
      sessionId: "moved-1",
      cwd: "/repo/apps/desktop",
    });
    expect(calls.map((c) => c.method)).toEqual([
      "initialize",
      "session/load",
      "session/list",
      "session/load",
    ]);
  });

  it("falls back to session/new when session/load rejects and resets attach flag", async () => {
    const attachEvents: boolean[] = [];

    const result = await Effect.runPromise(
      setupAcpSession({
        cwd: "/repo",
        savedSessionId: "expired-1",
        errorMessage: (e: Error) => e.message,
        onAttachChange: (attaching) => {
          attachEvents.push(attaching);
        },
        request: (method) => {
          if (method === "initialize") {
            return Effect.succeed({ agentCapabilities: { loadSession: true } });
          }
          if (method === "session/load") {
            return Effect.fail(new Error("Session not found"));
          }
          return Effect.succeed({ sessionId: "replacement-1" });
        },
      })
    );

    expect(attachEvents).toEqual([true, false]);
    expect(result).toEqual({
      kind: "new",
      sessionId: "replacement-1",
      cwd: "/repo",
      replacedPreviousSession: true,
      restoreError: "Session not found",
    });
  });
});
