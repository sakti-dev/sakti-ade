import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { Effect, Exit, Scope } from "effect";
import { describe, expect, it } from "vite-plus/test";

import type { ServerEvent, WorkspaceContextDto } from "../protocol.ts";
import { startRuntime } from "../runtime.ts";

/**
 * `GET /workspaces/:id/context` end-to-end: real files on disk, the live ACP
 * `available_commands_update` cache, canonical SQLite turns/blocks, and the
 * estimated usage split.
 */

const HARNESS_SCRIPT_PATH = path.resolve(
  import.meta.dirname,
  "../harness/mock-acp-harness.ts"
);

const AUTH = { authorization: "Bearer test-token" };

const makeTempDir = (prefix: string): string =>
  fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), prefix)));

const startTestRuntime = async (dir: string) => {
  const scope = Effect.runSync(Scope.make());
  const runtime = await Effect.runPromise(
    startRuntime({
      dbPath: path.join(dir, "history.sqlite3"),
      harnessScriptPath: HARNESS_SCRIPT_PATH,
      token: "test-token",
    }).pipe(Scope.provide(scope))
  );
  return { runtime, scope };
};

const writeFiles = (root: string, files: Record<string, string>): void => {
  for (const [relativePath, content] of Object.entries(files)) {
    const absolute = path.join(root, relativePath);
    fs.mkdirSync(path.dirname(absolute), { recursive: true });
    fs.writeFileSync(absolute, content);
  }
};

const registerProject = async (
  baseUrl: string,
  rootPath: string
): Promise<string> => {
  const response = await fetch(`${baseUrl}/projects`, {
    body: JSON.stringify({ rootPath }),
    headers: { "content-type": "application/json", ...AUTH },
    method: "POST",
  });
  const body = (await response.json()) as { project: { id: string } };
  return `${body.project.id}:plan`;
};

/** Reads the Context payload, failing loudly on a non-200 answer. */
const readContext = async (
  baseUrl: string,
  workspaceId: string
): Promise<WorkspaceContextDto> => {
  const response = await fetch(
    `${baseUrl}/workspaces/${encodeURIComponent(workspaceId)}/context`,
    { headers: AUTH }
  );
  if (!response.ok) {
    throw new Error(`context request failed with ${response.status}`);
  }
  return (await response.json()) as WorkspaceContextDto;
};

/** Resolves when the workspace's turn settles (or rejects on a timeout). */
const waitForTurnEnd = (ws: WebSocket, timeoutMs = 20_000): Promise<void> =>
  new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      reject(new Error("timed out waiting for turn.end"));
    }, timeoutMs);
    ws.addEventListener("message", (message) => {
      const event = JSON.parse(String(message.data)) as ServerEvent;
      if (event.type === "turn.end") {
        clearTimeout(timer);
        resolve();
      }
    });
  });

const openWs = async (url: string): Promise<WebSocket> => {
  let lastError: unknown;
  for (let attempt = 0; attempt < 15; attempt += 1) {
    try {
      const ws = new WebSocket(url);
      await new Promise<void>((resolve, reject) => {
        ws.addEventListener("open", () => resolve(), { once: true });
        ws.addEventListener("error", () => reject(new Error("ws failed")), {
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
  throw lastError instanceof Error ? lastError : new Error("ws failed");
};

const collectEvents = (ws: WebSocket): ServerEvent[] => {
  const events: ServerEvent[] = [];
  ws.addEventListener("message", (message) => {
    events.push(JSON.parse(String(message.data)) as ServerEvent);
  });
  return events;
};

const repositoryFiles: Record<string, string> = {
  ".agents/commands/triage.md": "Group the failing checks by root cause.\n",
  ".agents/skills/review/SKILL.md": "# Review\nAudit the diff adversarially.\n",
  ".agents/commands/ship.md": "Ship the Mission.\n",
  ".agents/rules/style.md": "Prefer early returns and named booleans.\n",
  ".agents/scripts.json": '{"scripts":{"test":"pnpm test"}}\n',
  ".agents/skills/deploy/SKILL.md": "# Deploy\nRun the release workflow.\n",
  "AGENTS.md":
    "# Agent Instructions\nRead PRODUCT.md before changing behaviour.\n",
  "CLAUDE.md": "Claude-only notes.\n",
  "README.md": "hello\n",
};

describe("workspace context", () => {
  it("discovers instruction files, declarative config, and the Plan role brief", async () => {
    const dir = makeTempDir("sakti-context-discover-");
    const { runtime, scope } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "repo");
      fs.mkdirSync(root);
      writeFiles(root, repositoryFiles);
      execFileSync("git", ["init", "-q", "-b", "main"], {
        cwd: root,
        stdio: "ignore",
      });
      const workspaceId = await registerProject(runtime.httpUrl, root);

      const body = await readContext(runtime.httpUrl, workspaceId);
      expect(body.kind).toBe("plan");
      expect(body.root).toBe(root);

      const byPath = new Map(
        body.system
          .filter((item) => item.path !== null)
          .map((item) => [item.path as string, item])
      );
      expect([...byPath.keys()].sort()).toEqual([
        ".agents/commands/ship.md",
        ".agents/commands/triage.md",
        ".agents/rules/style.md",
        ".agents/scripts.json",
        ".agents/skills/deploy/SKILL.md",
        ".agents/skills/review/SKILL.md",
        "AGENTS.md",
        "CLAUDE.md",
      ]);
      // GEMINI.md is absent: nothing is invented.
      expect(byPath.has("GEMINI.md")).toBe(false);

      const agents = byPath.get("AGENTS.md");
      expect(agents?.kind).toBe("instruction");
      expect(agents?.preview).toContain("Read PRODUCT.md");
      expect(agents?.chars).toBe(repositoryFiles["AGENTS.md"]?.length);
      expect(agents?.truncated).toBe(false);

      expect(byPath.get(".agents/scripts.json")?.kind).toBe("project_config");
      expect(byPath.get(".agents/rules/style.md")?.kind).toBe("rule");
      expect(byPath.get(".agents/skills/deploy/SKILL.md")?.kind).toBe("skill");
      expect(byPath.get(".agents/skills/review/SKILL.md")?.label).toBe(
        "review"
      );
      expect(byPath.get(".agents/commands/triage.md")?.kind).toBe("command");

      const roleBrief = body.system.find((item) => item.kind === "role_brief");
      expect(roleBrief?.label).toBe("Plan role brief");
      expect(roleBrief?.path).toBeNull();
      expect(roleBrief?.preview).toContain("Role: Plan");

      // No ACP session and no turns yet: honest empties.
      expect(body.availableCommands).toEqual([]);
      expect(body.history).toEqual([]);
      expect(body.usage.used).toBeNull();
      expect(body.usage.size).toBeNull();
      expect(body.systemChars).toBeGreaterThan(0);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
    }
  }, 60_000);

  it("clips oversized instruction files instead of reading them whole", async () => {
    const dir = makeTempDir("sakti-context-bounded-");
    const { runtime, scope } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "repo");
      fs.mkdirSync(root);
      writeFiles(root, {
        "AGENTS.md": "x".repeat(300_000),
        "README.md": "hello\n",
      });
      const workspaceId = await registerProject(runtime.httpUrl, root);

      const body = await readContext(runtime.httpUrl, workspaceId);
      const agents = body.system.find((item) => item.path === "AGENTS.md");
      expect(agents?.truncated).toBe(true);
      expect(agents?.preview).toBe("");
      expect(agents?.detail).toContain("larger than");
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
    }
  }, 60_000);

  it("reports live ACP commands, canonical history, and estimated usage shares", async () => {
    const dir = makeTempDir("sakti-context-live-");
    const { runtime, scope } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "repo");
      fs.mkdirSync(root);
      writeFiles(root, repositoryFiles);
      execFileSync("git", ["init", "-q", "-b", "main"], {
        cwd: root,
        stdio: "ignore",
      });
      const workspaceId = await registerProject(runtime.httpUrl, root);

      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const events = collectEvents(ws);
      const settled = waitForTurnEnd(ws);
      ws.send(
        JSON.stringify({
          text: "explain the inspector",
          type: "chat.send",
          workspaceId,
        })
      );
      await settled;
      ws.close();

      const body = await readContext(runtime.httpUrl, workspaceId);

      // Live `available_commands_update` reported by the harness on session open.
      expect(body.availableCommands.map((command) => command.name)).toEqual([
        "compact",
        "init",
      ]);
      expect(body.availableCommands[0]?.description).toContain("Compress");
      const commandItems = body.system.filter(
        (item) => item.kind === "acp_command"
      );
      expect(commandItems.map((item) => item.label)).toEqual([
        "/compact",
        "/init",
      ]);
      expect(commandItems[0]?.path).toBeNull();

      // Canonical SQLite history: the user prompt plus streamed assistant and
      // tool blocks, each carrying its real payload.
      const labels = body.history.map((item) => item.label);
      expect(labels[0]).toBe("USER");
      expect(labels).toContain("ASSISTANT");
      expect(labels.some((label) => label.startsWith("TOOL"))).toBe(true);
      const user = body.history[0];
      expect(user?.payload).toBe("explain the inspector");
      expect(user?.payloadKind).toBe("text");
      expect(user?.chars).toBe("explain the inspector".length);
      const assistant = body.history.find((item) => item.label === "ASSISTANT");
      expect(assistant?.payloadKind).toBe("json");
      // Streamed deltas may settle into more than one assistant block.
      expect(
        body.history
          .filter((item) => item.label === "ASSISTANT")
          .some((item) => item.preview.includes("Echo:"))
      ).toBe(true);
      const tool = body.history.find((item) => item.label.startsWith("TOOL"));
      expect(tool?.payload).toContain("tool_call");
      expect(body.historyChars).toBeGreaterThan(0);

      // Live coalesced ACP usage: the mock reports 1000 / 8000 on every turn.
      expect(body.usage.used).toBe(1000);
      expect(body.usage.size).toBe(8000);
      expect(body.usage.estimated).toBe(true);
      const [system, userSegment, assistantSegment] = body.usage.segments;
      expect(system?.id).toBe("system");
      expect(userSegment?.id).toBe("user");
      expect(assistantSegment?.id).toBe("assistant");
      // Shares are proportional to discovered vs history characters and sum
      // back to the ACP total (rounding aside).
      expect(system?.chars).toBe(body.systemChars);
      expect(userSegment?.chars).toBe(user.chars);
      const totalChars =
        (system?.chars ?? 0) +
        (userSegment?.chars ?? 0) +
        (assistantSegment?.chars ?? 0);
      expect(totalChars).toBe(body.systemChars + body.historyChars);
      const estimated =
        (system?.tokens ?? 0) +
        (userSegment?.tokens ?? 0) +
        (assistantSegment?.tokens ?? 0);
      expect(Math.abs(estimated - 1000)).toBeLessThanOrEqual(2);
      expect(system?.tokens).toBeGreaterThan(0);
      expect(userSegment?.tokens).toBeGreaterThan(0);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
    }
  }, 120_000);

  it("answers 404 for an unknown workspace", async () => {
    const dir = makeTempDir("sakti-context-unknown-");
    const { runtime, scope } = await startTestRuntime(dir);
    try {
      const response = await fetch(
        `${runtime.httpUrl}/workspaces/does-not-exist/context`,
        { headers: AUTH }
      );
      expect(response.status).toBe(404);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
    }
  }, 60_000);
});
