import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { Effect, Exit, Scope } from "effect";
import { describe, expect, it } from "vite-plus/test";

import type { ServerEvent } from "../protocol.ts";
import type { RuntimeHandle } from "../runtime.ts";
import { startRuntime } from "../runtime.ts";

const HARNESS_SCRIPT_PATH = path.resolve(
  import.meta.dirname,
  "../harness/mock-acp-harness.ts"
);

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
  label: string
): Promise<RuntimeAndScope> => {
  const scope = Effect.runSync(Scope.make());
  const runtime = await Effect.runPromise(
    startRuntime({
      dbPath: path.join(dir, `${label}.sqlite3`),
      harnessScriptPath: HARNESS_SCRIPT_PATH,
      token: "test-token",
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

const configsOf = (
  events: readonly ServerEvent[]
): Extract<ServerEvent, { type: "workspace.config" }>[] =>
  events.filter(
    (e): e is Extract<ServerEvent, { type: "workspace.config" }> =>
      e.type === "workspace.config"
  );

const lastConfigOf = (
  events: readonly ServerEvent[]
): Extract<ServerEvent, { type: "workspace.config" }> | undefined =>
  configsOf(events).at(-1);

const usagesOf = (
  events: readonly ServerEvent[]
): Extract<ServerEvent, { type: "workspace.usage" }>[] =>
  events.filter(
    (e): e is Extract<ServerEvent, { type: "workspace.usage" }> =>
      e.type === "workspace.usage"
  );

const turnEndsOf = (
  events: readonly ServerEvent[]
): Extract<ServerEvent, { type: "turn.end" }>[] =>
  events.filter(
    (e): e is Extract<ServerEvent, { type: "turn.end" }> =>
      e.type === "turn.end"
  );

const noticesOf = (
  events: readonly ServerEvent[]
): Extract<ServerEvent, { type: "acp.update" }>[] =>
  events.filter(
    (e): e is Extract<ServerEvent, { type: "acp.update" }> =>
      e.type === "acp.update" && e.payload.kind === "notice"
  );

const chunkUpdatesOf = (
  events: readonly ServerEvent[]
): Extract<ServerEvent, { type: "acp.update" }>[] =>
  events.filter(
    (e): e is Extract<ServerEvent, { type: "acp.update" }> =>
      e.type === "acp.update" &&
      (e.payload.kind === "text" || e.payload.kind === "thinking")
  );

interface HistoryTurn {
  readonly userText: string;
  readonly status: string;
  readonly blocks: readonly {
    readonly kind: string;
    readonly payload: { readonly kind: string };
  }[];
}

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

describe("live ACP configOptions, usage coalescing, and /compact", () => {
  it("publishes live configOptions on session open and round-trips workspace.setConfig through session/set_config_option", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-config-"));
    const { runtime, scope } = await startTestRuntime(dir, "config");
    const workspaceId = "ws-config-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      sendCommand(ws, { type: "workspace.subscribe", workspaceId });
      // No live session yet: replay is the saved-prefs placeholder.
      await waitForCondition(
        () => configsOf(events).length >= 1,
        "config replay on subscribe"
      );
      const placeholder = configsOf(events)[0];
      expect(placeholder?.configOptions).toEqual([]);
      expect(placeholder?.selected).toEqual({});

      sendCommand(ws, { type: "chat.send", workspaceId, text: "hello" });
      await waitForCondition(
        () =>
          chunkUpdatesOf(events).length > 0 && turnEndsOf(events).length >= 1,
        "first turn to complete"
      );

      const live = lastConfigOf(events);
      expect(live?.configOptions.map((o) => o.id)).toEqual([
        "model",
        "thinking",
        "mode",
      ]);
      expect(live?.selected).toEqual({
        modelId: "mistral-large",
        thinkingLevel: "medium",
        mode: "ask",
      });
      // Per-model `_meta.thinking_levels` survives normalization.
      const modelOption = live?.configOptions.find((o) => o.id === "model");
      expect(modelOption?.options[0]?.meta).toEqual({
        thinkingLevels: ["low", "medium", "high"],
      });
      expect(modelOption?.options[1]?.meta).toBeUndefined();

      // Model change: persisted + applied live via session/set_config_option.
      // The harness echo (`config_option_update`) syncs the confirmed
      // selection, so the harness-default thinking level lands too.
      sendCommand(ws, {
        type: "workspace.setConfig",
        workspaceId,
        configId: "model",
        value: "mistral-small",
      });
      await waitForCondition(
        () => lastConfigOf(events)?.selected.modelId === "mistral-small",
        "model setConfig applied"
      );
      const persisted = await Effect.runPromise(
        runtime.historyStore.getWorkspaceConfig(workspaceId)
      );
      expect(persisted).toEqual({
        workspaceId,
        modelId: "mistral-small",
        thinkingLevel: "medium",
      });

      // Thinking change round-trips too.
      sendCommand(ws, {
        type: "workspace.setConfig",
        workspaceId,
        configId: "thinking",
        value: "high",
      });
      await waitForCondition(
        () => lastConfigOf(events)?.selected.thinkingLevel === "high",
        "thinking setConfig applied"
      );

      // Mode is runtime-only: applied over ACP, never persisted in SQLite.
      sendCommand(ws, {
        type: "workspace.setConfig",
        workspaceId,
        configId: "mode",
        value: "full_access",
      });
      await waitForCondition(
        () => lastConfigOf(events)?.selected.mode === "full_access",
        "mode setConfig applied"
      );
      const afterMode = await Effect.runPromise(
        runtime.historyStore.getWorkspaceConfig(workspaceId)
      );
      expect(afterMode).toEqual({
        workspaceId,
        modelId: "mistral-small",
        thinkingLevel: "high",
      });

      // Reconnect: workspace.subscribe replays the live configuration.
      const ws2 = await openWs(`${runtime.wsUrl}?token=test-token`);
      const replayed = collectEvents(ws2);
      sendCommand(ws2, { type: "workspace.subscribe", workspaceId });
      await waitForCondition(
        () => configsOf(replayed).length >= 1,
        "live config replay on resubscribe"
      );
      expect(lastConfigOf(replayed)?.selected).toEqual({
        modelId: "mistral-small",
        thinkingLevel: "high",
        mode: "full_access",
      });
      ws2.close();

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("persists workspace.setConfig while no session is live and applies it on the next session open", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-config-late-"));
    const { runtime, scope } = await startTestRuntime(dir, "config-late");
    const workspaceId = "ws-config-late-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      // No turn yet: no ACP subprocess, so this only persists the preference.
      sendCommand(ws, {
        type: "workspace.setConfig",
        workspaceId,
        configId: "model",
        value: "mistral-small",
      });
      await waitForCondition(
        () => configsOf(events).length >= 1,
        "saved-pref replay with no live session"
      );
      expect(configsOf(events)[0]?.configOptions).toEqual([]);
      expect(configsOf(events)[0]?.selected).toEqual({
        modelId: "mistral-small",
      });
      expect(
        await Effect.runPromise(
          runtime.historyStore.getWorkspaceConfig(workspaceId)
        )
      ).toEqual({
        workspaceId,
        modelId: "mistral-small",
        thinkingLevel: null,
      });

      // Next session open applies the persisted preference over ACP.
      sendCommand(ws, { type: "chat.send", workspaceId, text: "hello" });
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "first turn after persisted pref"
      );
      const live = lastConfigOf(events);
      expect(live?.configOptions.length).toBeGreaterThan(0);
      expect(live?.selected).toEqual({
        modelId: "mistral-small",
        thinkingLevel: "medium",
        mode: "ask",
      });

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("coalesces usage_update frames into deduplicated workspace.usage events", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-usage-"));
    const { runtime, scope } = await startTestRuntime(dir, "usage");
    const workspaceId = "ws-usage-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);
      sendCommand(ws, { type: "workspace.subscribe", workspaceId });

      sendCommand(ws, { type: "chat.send", workspaceId, text: "usage_dedupe" });
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "usage turn end"
      );

      // Four raw frames → two coalesced events: the duplicate used+size pair
      // and the size-less frame (size carried forward) never reach the wire.
      expect(usagesOf(events).map((e) => [e.used, e.size])).toEqual([
        [500, 8000],
        [600, 8000],
      ]);

      // Subscribe replay includes the latest coalesced usage.
      const ws2 = await openWs(`${runtime.wsUrl}?token=test-token`);
      const replayed = collectEvents(ws2);
      sendCommand(ws2, { type: "workspace.subscribe", workspaceId });
      await waitForCondition(
        () => usagesOf(replayed).length >= 1,
        "usage replay on resubscribe"
      );
      expect([
        usagesOf(replayed)[0]?.used,
        usagesOf(replayed)[0]?.size,
      ]).toEqual([600, 8000]);
      ws2.close();

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("/compact absorbs raw churn into one persistent info notice and keeps post-compaction usage", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-compact-"));
    const { runtime, scope } = await startTestRuntime(dir, "compact");
    const workspaceId = "ws-compact-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      sendCommand(ws, { type: "chat.send", workspaceId, text: "/compact" });
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "/compact turn end"
      );

      // Raw compaction chunks never surface as normal bubbles.
      expect(chunkUpdatesOf(events)).toEqual([]);
      const notices = noticesOf(events);
      expect(notices).toHaveLength(1);
      expect(notices[0]?.settled).toBe(true);
      expect(notices[0]?.payload).toEqual({
        kind: "notice",
        tone: "info",
        label: "Context compacted",
      });
      expect(turnEndsOf(events)[0]?.status).toBe("completed");

      // Non-stale harness: compaction-time frames are real context numbers.
      expect(usagesOf(events).map((e) => e.used)).toEqual([7900, 900]);

      // The divider is durable: it reloads from SQLite as a notice block.
      const turns = await fetchTurns(runtime, workspaceId);
      expect(turns).toHaveLength(1);
      expect(turns[0]?.userText).toBe("/compact");
      expect(turns[0]?.blocks.map((b) => [b.kind, b.payload.kind])).toEqual([
        ["text", "text"],
        ["notice", "notice"],
      ]);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("/compact failure settles one error notice and a failed turn", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-compact-fail-"));
    const { runtime, scope } = await startTestRuntime(dir, "compact-fail");
    const workspaceId = "ws-compact-fail-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "/compact compact_fail",
      });
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "failed /compact turn end"
      );

      expect(chunkUpdatesOf(events)).toEqual([]);
      expect(turnEndsOf(events)[0]?.status).toBe("error");
      const notices = noticesOf(events);
      expect(notices).toHaveLength(1);
      expect(notices[0]?.payload).toEqual({
        kind: "notice",
        tone: "error",
        label: "Context compaction failed",
        detail: "compaction failed: provider error",
      });

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("/compact cancellation settles a warning notice and preserves prior usage", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-compact-cancel-"));
    const { runtime, scope } = await startTestRuntime(dir, "compact-cancel");
    const workspaceId = "ws-compact-cancel-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      // Establish real usage first (echo prompts report 1000/8000).
      sendCommand(ws, { type: "chat.send", workspaceId, text: "hello" });
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "warm-up turn end"
      );
      expect(usagesOf(events).at(-1)?.used).toBe(1000);

      sendCommand(ws, {
        type: "chat.send",
        workspaceId,
        text: "/compact compact_cancel",
      });
      await waitForCondition(
        () =>
          noticesOf(events).length >= 1 ||
          turnEndsOf(events).some((e) => e.status === "completed"),
        "/compact_cancel streaming"
      );
      sendCommand(ws, { type: "chat.cancel", workspaceId });
      await waitForCondition(
        () => turnEndsOf(events).length >= 2,
        "cancelled /compact turn end"
      );

      const cancelled = turnEndsOf(events).at(-1);
      expect(cancelled?.status).toBe("cancelled");
      const notices = noticesOf(events);
      expect(notices).toHaveLength(1);
      expect(notices[0]?.payload).toEqual({
        kind: "notice",
        tone: "warning",
        label: "Context compaction skipped",
        detail: "Cancelled before completion",
      });
      // Prior usage survives a cancelled compaction.
      expect(usagesOf(events).at(-1)?.used).toBe(1000);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("on an antigravity workspace, drops in-compaction usage frames and resets used (keeping size) on success", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-compact-stale-"));
    const { runtime, scope } = await startTestRuntime(dir, "compact-stale");
    const workspaceId = "ws-compact-stale-1";
    await seedWorkspace(runtime, workspaceId);

    try {
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);

      // `compactionUsageIsStale` is a per-workspace dialect hook now, so the
      // workspace has to run on `agy` rather than the default `vibe-acp`.
      sendCommand(ws, {
        type: "workspace.setHarness",
        workspaceId,
        harnessId: "antigravity",
      });
      await waitForCondition(
        () =>
          lastConfigOf(events)?.harnessId === "antigravity" &&
          lastConfigOf(events)?.promptSteers === true,
        "antigravity harness config"
      );

      sendCommand(ws, { type: "chat.send", workspaceId, text: "hello" });
      await waitForCondition(
        () => turnEndsOf(events).length >= 1,
        "warm-up turn end"
      );
      const beforeCompact = usagesOf(events).length;
      expect(usagesOf(events).at(-1)?.used).toBe(1000);

      sendCommand(ws, { type: "chat.send", workspaceId, text: "/compact" });
      await waitForCondition(
        () => turnEndsOf(events).length >= 2,
        "stale /compact turn end"
      );

      // Both in-compaction frames (stale spike + post) were dropped, then the
      // success reset publishes used:null with the preserved window size.
      const afterCompact = usagesOf(events).slice(beforeCompact);
      expect(afterCompact.map((e) => [e.used, e.size])).toEqual([[null, 8000]]);
      // The harness-switch divider is its own notice; the compaction turn
      // still collapses into exactly one.
      expect(
        noticesOf(events).filter(
          (e) =>
            e.payload.kind === "notice" &&
            e.payload.label === "Context compacted"
        )
      ).toHaveLength(1);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
