import { Effect, Exit, Scope } from "effect";
import { describe, expect, it } from "vite-plus/test";

import {
  makeAcpReplayIdleTracker,
  setupAcpSession,
} from "../harness/acp-session-setup.ts";

const waitForCondition = (
  condition: () => boolean,
  label: string,
  timeoutMs = 5_000
): Promise<void> =>
  new Promise((resolve, reject) => {
    const startedAt = Date.now();
    const interval = setInterval(() => {
      if (condition()) {
        clearInterval(interval);
        resolve();
        return;
      }
      if (Date.now() - startedAt > timeoutMs) {
        clearInterval(interval);
        reject(new Error(`timed out waiting for ${label}`));
      }
    }, 10);
  });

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
      configOptions: [],
      supportsNativeRestore: true,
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
      configOptions: [],
      supportsNativeRestore: true,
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
      configOptions: [],
      supportsNativeRestore: true,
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
      configOptions: [],
      supportsNativeRestore: true,
    });
  });

  it("captures normalized configOptions from session/new and session/load", async () => {
    const rawConfigOptions = [
      {
        id: "model",
        name: "Model",
        currentValue: "mistral-large",
        options: [
          {
            value: "mistral-large",
            name: "Mistral Large",
            _meta: { thinking_levels: ["low", "high"] },
          },
        ],
      },
      { id: "thinking", name: "Thinking", currentValue: null, options: [] },
    ];

    const created = await Effect.runPromise(
      setupAcpSession({
        cwd: "/repo",
        savedSessionId: null,
        errorMessage: (e: Error) => e.message,
        request: (method) => {
          if (method === "initialize") {
            return Effect.succeed({ agentCapabilities: { loadSession: true } });
          }
          return Effect.succeed({
            sessionId: "new-session-2",
            configOptions: rawConfigOptions,
          });
        },
      })
    );

    expect(created.configOptions).toEqual([
      {
        id: "model",
        name: "Model",
        currentValue: "mistral-large",
        options: [
          {
            value: "mistral-large",
            name: "Mistral Large",
            meta: { thinkingLevels: ["low", "high"] },
          },
        ],
      },
      { id: "thinking", name: "Thinking", options: [] },
    ]);

    const loaded = await Effect.runPromise(
      setupAcpSession({
        cwd: "/repo",
        savedSessionId: "saved-2",
        errorMessage: (e: Error) => e.message,
        request: (method) =>
          Effect.succeed(
            method === "initialize"
              ? { agentCapabilities: { loadSession: true } }
              : { configOptions: rawConfigOptions }
          ),
      })
    );

    expect(loaded.kind).toBe("load");
    expect(loaded.configOptions.map((o) => o.id)).toEqual([
      "model",
      "thinking",
    ]);
  });

  it("fails initialize with a startup timeout error when the agent hangs", async () => {
    const error = await Effect.runPromise(
      setupAcpSession({
        cwd: "/repo",
        savedSessionId: null,
        startupTimeoutMs: 100,
        timeoutError: (message) => new Error(message),
        errorMessage: (e: Error) => e.message,
        request: (method) =>
          method === "initialize"
            ? Effect.never
            : Effect.fail(new Error(`unexpected ${method}`)),
      }).pipe(Effect.flip)
    );

    expect(error.message).toContain("initialize timed out after 100 ms");
  });

  it("times out a hung session/load and falls back to session/new, resetting attach", async () => {
    const attachEvents: boolean[] = [];
    const calls: string[] = [];

    const result = await Effect.runPromise(
      setupAcpSession({
        cwd: "/repo",
        savedSessionId: "saved-hang",
        startupTimeoutMs: 100,
        timeoutError: (message) => new Error(message),
        errorMessage: (e: Error) => e.message,
        onAttachChange: (attaching) => {
          attachEvents.push(attaching);
        },
        request: (method) => {
          calls.push(method);
          if (method === "initialize") {
            return Effect.succeed({ agentCapabilities: { loadSession: true } });
          }
          if (method === "session/load") {
            return Effect.never;
          }
          return Effect.succeed({ sessionId: "fresh-1" });
        },
      })
    );

    expect(result.kind).toBe("new");
    expect(result.sessionId).toBe("fresh-1");
    if (result.kind === "new") {
      expect(result.replacedPreviousSession).toBe(true);
      expect(result.restoreError).toContain("session/load timed out");
    }
    // The attach suppression is always cleared, even on timeout.
    expect(attachEvents).toEqual([true, false]);
    expect(calls).toEqual(["initialize", "session/load", "session/new"]);
  });

  it("wins session/load provisionally on replay idle and adopts late configOptions", async () => {
    const tracker = makeAcpReplayIdleTracker();
    const scope = Effect.runSync(Scope.make());
    const attachEvents: boolean[] = [];
    const lateConfigIds: string[] = [];
    const startedAt = Date.now();
    try {
      const result = await Effect.runPromise(
        setupAcpSession({
          cwd: "/repo",
          savedSessionId: "saved-slow",
          startupTimeoutMs: 3_000,
          sessionLoadReplayIdleGapMs: 80,
          timeoutError: (message) => new Error(message),
          errorMessage: (e: Error) => e.message,
          replayTracker: tracker,
          loadScope: scope,
          onAttachChange: (attaching) => {
            attachEvents.push(attaching);
          },
          onLateConfigOptions: (configOptions) =>
            Effect.sync(() => {
              lateConfigIds.push(...configOptions.map((option) => option.id));
            }),
          request: (method) => {
            if (method === "initialize") {
              return Effect.succeed({
                agentCapabilities: { loadSession: true },
              });
            }
            if (method === "session/load") {
              // Replay a few updates, then answer much later than the
              // replay-idle gap: the provisional win must fire first.
              return Effect.gen(function* () {
                for (let i = 0; i < 3; i += 1) {
                  yield* Effect.sync(() => tracker.noteReplayActivity());
                  yield* Effect.sleep(30);
                }
                yield* Effect.sleep(800);
                return {
                  configOptions: [
                    {
                      id: "model",
                      name: "Model",
                      currentValue: "mistral-large",
                      options: [
                        { value: "mistral-large", name: "Mistral Large" },
                      ],
                    },
                  ],
                };
              });
            }
            return Effect.fail(new Error(`unexpected ${method}`));
          },
        })
      );
      const elapsed = Date.now() - startedAt;

      expect(result.kind).toBe("load");
      expect(result.sessionId).toBe("saved-slow");
      // Provisional: the real response has not arrived yet.
      expect(result.configOptions).toEqual([]);
      expect(elapsed).toBeLessThan(600);
      // Attach suppression cleared when the provisional win returned.
      expect(attachEvents).toEqual([true, false]);

      // The real session/load response lands late; its configOptions are
      // handed to the late-adoption callback from the scoped fiber.
      await waitForCondition(
        () => lateConfigIds.length > 0,
        "late config adoption"
      );
      expect(lateConfigIds).toContain("model");
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
    }
  });

  it("marks supportsNativeRestore false when the agent advertises no restore capability", async () => {
    const result = await Effect.runPromise(
      setupAcpSession({
        cwd: "/repo",
        savedSessionId: "saved-3",
        errorMessage: (e: Error) => e.message,
        request: (method) => {
          if (method === "initialize") {
            return Effect.succeed({
              agentCapabilities: { sessionCapabilities: { list: {} } },
            });
          }
          return Effect.succeed({ sessionId: "fresh-1" });
        },
      })
    );

    expect(result.kind).toBe("new");
    expect(result.supportsNativeRestore).toBe(false);
  });
});
