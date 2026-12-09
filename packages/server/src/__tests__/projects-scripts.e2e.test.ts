import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { Effect, Exit, Scope } from "effect";
import { describe, expect, it } from "vite-plus/test";

import type {
  ProjectWithWorkspacesDto,
  ServerEvent,
  WorkspaceScriptsDto,
} from "../protocol.ts";
import { startRuntime } from "../runtime.ts";

const HARNESS_SCRIPT_PATH = path.resolve(
  import.meta.dirname,
  "../harness/mock-acp-harness.ts"
);

const AUTH = { authorization: "Bearer test-token" };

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
  return { scope, runtime };
};

const registerProject = async (
  baseUrl: string,
  rootPath: string,
  name?: string
): Promise<{ status: number; project: ProjectWithWorkspacesDto }> => {
  const response = await fetch(`${baseUrl}/projects`, {
    body: JSON.stringify(
      name === undefined ? { rootPath } : { name, rootPath }
    ),
    headers: { "content-type": "application/json", ...AUTH },
    method: "POST",
  });
  const body = (await response.json()) as {
    project?: ProjectWithWorkspacesDto;
  };
  return {
    project: body.project as ProjectWithWorkspacesDto,
    status: response.status,
  };
};

const gitInitWithCommit = (dir: string): void => {
  execFileSync("git", ["init", "-q"], { cwd: dir });
  execFileSync("git", ["config", "user.email", "test@example.com"], {
    cwd: dir,
  });
  execFileSync("git", ["config", "user.name", "Test"], { cwd: dir });
  fs.writeFileSync(path.join(dir, "README.md"), "demo\n");
  execFileSync("git", ["add", "."], { cwd: dir });
  execFileSync("git", ["commit", "-q", "-m", "init"], { cwd: dir });
};

const isProcessAlive = (pid: number): boolean => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

const LONG_SCRIPT =
  "node -e \"console.log('PID=' + process.pid); process.on('SIGTERM', () => process.exit(0)); setInterval(() => {}, 1000)\"";

const writeScriptsConfig = (
  dir: string,
  content: Record<string, unknown>,
  fileName: "sakti.json" | "scripts.json" = "sakti.json"
): void => {
  fs.mkdirSync(path.join(dir, ".agents"), { recursive: true });
  fs.writeFileSync(
    path.join(dir, ".agents", fileName),
    JSON.stringify(content)
  );
};

const collectScriptEvents = (
  ws: WebSocket,
  scriptName: string
): {
  outputs: Promise<string[]>;
  statusStates: Promise<string[]>;
} => {
  const outputs: string[] = [];
  const statusStates: string[] = [];
  let resolveOutputs: ((value: string[]) => void) | undefined;
  const outputsPromise = new Promise<string[]>((resolve) => {
    resolveOutputs = resolve;
  });
  ws.addEventListener("message", (message) => {
    const event = JSON.parse(String(message.data)) as ServerEvent;
    if (event.type === "script.output" && event.script === scriptName) {
      outputs.push(event.data);
      resolveOutputs?.(outputs);
    }
    if (event.type === "script.status" && event.script === scriptName) {
      statusStates.push(event.state);
      if (event.state !== "running") {
        resolveOutputs?.(outputs);
      }
    }
  });
  return {
    outputs: outputsPromise,
    statusStates: statusStatesPromise(statusStates),
  };
};

const statusStatesPromise = (statusStates: string[]): Promise<string[]> =>
  new Promise<string[]>((resolve) => {
    const check = () => {
      if (statusStates.length > 0) {
        resolve(statusStates);
      } else {
        setTimeout(check, 25);
      }
    };
    check();
  });

describe("projects HTTP CRUD", () => {
  it("registers a folder, auto-creates its Plan workspace, and dedupes by root path", async () => {
    const dir = makeTempDir("sakti-projects-crud-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const unauthorized = await fetch(`${runtime.httpUrl}/projects`);
      expect(unauthorized.status).toBe(401);

      const empty = await fetch(`${runtime.httpUrl}/projects`, {
        headers: AUTH,
      });
      expect(
        ((await empty.json()) as { projects: unknown[] }).projects
      ).toStrictEqual([]);

      const root = path.join(dir, "my-app");
      fs.mkdirSync(root);
      const created = await registerProject(runtime.httpUrl, root, "My App");
      expect(created.status).toBe(201);
      expect(created.project.id).toBe("my-app");
      expect(created.project.name).toBe("My App");
      expect(created.project.rootPath).toBe(root);
      expect(created.project.defaultBranch).toBeNull();
      expect(created.project.updatedAt).not.toBeNull();
      expect(created.project.workspaces).toStrictEqual([
        {
          baseBranch: null,
          branch: null,
          goal: null,
          id: "my-app:plan",
          kind: "plan",
          name: "Plan",
          overridesProfile: false,
          pendingApproval: null,
          phase: "done",
          projectId: "my-app",
          verifyRound: 0,
          specSummary: null,
          status: "todo",
          workflow: "full",
          worktreePath: root,
        },
      ]);

      // Same folder registered again returns the existing project.
      const again = await registerProject(runtime.httpUrl, root);
      expect(again.status).toBe(200);
      expect(again.project.id).toBe("my-app");

      const listed = await fetch(`${runtime.httpUrl}/projects`, {
        headers: AUTH,
      });
      const body = (await listed.json()) as {
        projects: ProjectWithWorkspacesDto[];
      };
      expect(body.projects).toHaveLength(1);
      expect(body.projects[0].workspaces[0].id).toBe("my-app:plan");

      const invalid = await fetch(`${runtime.httpUrl}/projects`, {
        body: JSON.stringify({ rootPath: "relative/path" }),
        headers: { "content-type": "application/json", ...AUTH },
        method: "POST",
      });
      expect(invalid.status).toBe(400);

      const deleted = await fetch(
        `${runtime.httpUrl}/projects/${created.project.id}`,
        { headers: AUTH, method: "DELETE" }
      );
      expect(deleted.status).toBe(204);

      const afterDelete = await fetch(`${runtime.httpUrl}/projects`, {
        headers: AUTH,
      });
      expect(
        ((await afterDelete.json()) as { projects: unknown[] }).projects
      ).toStrictEqual([]);

      const deleteAgain = await fetch(
        `${runtime.httpUrl}/projects/${created.project.id}`,
        { headers: AUTH, method: "DELETE" }
      );
      expect(deleteAgain.status).toBe(404);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("workspace onboarding inspection", () => {
  it("reports missing git commit, AGENTS.md, and .agents/sakti.json for uninitialized folders", async () => {
    const dir = makeTempDir("sakti-onboarding-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "fresh-repo");
      fs.mkdirSync(root);
      const { project } = await registerProject(
        runtime.httpUrl,
        root,
        "fresh-repo"
      );

      const response = await fetch(
        `${runtime.httpUrl}/workspaces/${encodeURIComponent(project.id + ":plan")}/onboarding`,
        { headers: AUTH }
      );
      expect(response.ok).toBe(true);
      const status = (await response.json()) as {
        hasAgentsMd: boolean;
        hasGitCommit: boolean;
        hasAgentsScripts: boolean;
        kind: string;
        scripts: unknown[];
      };
      expect(status.hasGitCommit).toBe(false);
      expect(status.hasAgentsMd).toBe(false);
      expect(status.hasAgentsScripts).toBe(false);
      expect(status.scripts).toStrictEqual([]);
      expect(status.kind).toBe("plan");

      const unknown = await fetch(
        `${runtime.httpUrl}/workspaces/who-dis/onboarding`,
        { headers: AUTH }
      );
      expect(unknown.status).toBe(404);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("reports an onboarded folder with scripts from .agents/sakti.json", async () => {
    const dir = makeTempDir("sakti-onboarded-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "ready-repo");
      fs.mkdirSync(root);
      gitInitWithCommit(root);
      fs.writeFileSync(path.join(root, "AGENTS.md"), "# Agents\n");
      writeScriptsConfig(root, {
        scripts: {
          check: "pnpm check",
          server: { command: "vite", cwd: "apps/web" },
        },
      });

      const { project } = await registerProject(
        runtime.httpUrl,
        root,
        "ready-repo"
      );
      const response = await fetch(
        `${runtime.httpUrl}/workspaces/${encodeURIComponent(project.id + ":plan")}/onboarding`,
        { headers: AUTH }
      );
      const status = (await response.json()) as {
        hasAgentsMd: boolean;
        hasGitCommit: boolean;
        hasAgentsScripts: boolean;
        scripts: { command: string; cwd?: string; name: string }[];
      };
      expect(status.hasGitCommit).toBe(true);
      expect(status.hasAgentsMd).toBe(true);
      expect(status.hasAgentsScripts).toBe(true);
      expect(status.scripts).toStrictEqual([
        { command: "pnpm check", name: "check" },
        { command: "vite", cwd: "apps/web", name: "server" },
      ]);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});

describe("script runner", () => {
  it("lists declared scripts and runs a script to completion with streamed output (legacy .agents/scripts.json)", async () => {
    const dir = makeTempDir("sakti-scripts-run-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "runner-app");
      fs.mkdirSync(root);
      writeScriptsConfig(
        root,
        { scripts: { hello: "echo script-hello-output" } },
        "scripts.json"
      );
      const { project } = await registerProject(
        runtime.httpUrl,
        root,
        "runner-app"
      );
      const workspaceId = `${project.id}:plan`;

      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const { outputs, statusStates } = collectScriptEvents(ws, "hello");

      const listResponse = await fetch(
        `${runtime.httpUrl}/workspaces/${encodeURIComponent(workspaceId)}/scripts`,
        { headers: AUTH }
      );
      expect(listResponse.ok).toBe(true);
      const list = (await listResponse.json()) as WorkspaceScriptsDto;
      expect(list.scripts).toStrictEqual([
        { command: "echo script-hello-output", name: "hello" },
      ]);
      expect(list.states).toStrictEqual([{ script: "hello", state: "idle" }]);

      const startResponse = await fetch(
        `${runtime.httpUrl}/workspaces/${encodeURIComponent(workspaceId)}/scripts/hello/start`,
        { headers: AUTH, method: "POST" }
      );
      expect(startResponse.ok).toBe(true);
      const startBody = (await startResponse.json()) as {
        script: { script: string; state: string };
      };
      expect(["running", "exited"]).toContain(startBody.script.state);

      const collected = await waitFor(outputs, "script output");
      expect(collected.join("")).toContain("script-hello-output");

      const states = await waitFor(statusStates, "script exited status");
      expect(states[0]).toBe("running");
      expect(states.at(-1)).toBe("exited");

      const unknownScript = await fetch(
        `${runtime.httpUrl}/workspaces/${encodeURIComponent(workspaceId)}/scripts/nope/start`,
        { headers: AUTH, method: "POST" }
      );
      expect(unknownScript.status).toBe(404);

      const unknownWorkspace = await fetch(
        `${runtime.httpUrl}/workspaces/ghost/scripts`,
        { headers: AUTH }
      );
      expect(unknownWorkspace.status).toBe(404);

      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("stops and restarts long-running scripts, killing the child process", async () => {
    const dir = makeTempDir("sakti-scripts-stop-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "long-app");
      fs.mkdirSync(root);
      writeScriptsConfig(root, { scripts: { long: LONG_SCRIPT } });
      const { project } = await registerProject(
        runtime.httpUrl,
        root,
        "long-app"
      );
      const workspaceId = `${project.id}:plan`;
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const { outputs } = collectScriptEvents(ws, "long");
      const stateUrl = (action: string) =>
        `${runtime.httpUrl}/workspaces/${encodeURIComponent(workspaceId)}/scripts/long/${action}`;

      const start = await (
        await fetch(stateUrl("start"), { headers: AUTH, method: "POST" })
      ).json();
      expect((start as { script: { state: string } }).script.state).toBe(
        "running"
      );

      // Idempotent start: no double spawn while already running.
      const startAgain = await (
        await fetch(stateUrl("start"), { headers: AUTH, method: "POST" })
      ).json();
      expect((startAgain as { script: { state: string } }).script.state).toBe(
        "running"
      );

      const output = await waitFor(outputs, "long script pid output");
      const pidLine = output.join("").match(/PID=(\d+)/u);
      expect(pidLine).not.toBeNull();
      const pid = Number(pidLine?.[1]);
      expect(isProcessAlive(pid)).toBe(true);

      const stop = await (
        await fetch(stateUrl("stop"), { headers: AUTH, method: "POST" })
      ).json();
      expect((stop as { script: { state: string } }).script.state).toBe("idle");
      await waitFor(
        (async () => {
          while (isProcessAlive(pid)) {
            await new Promise((resolve) => setTimeout(resolve, 25));
          }
        })(),
        "child process to die after stop"
      );
      expect(isProcessAlive(pid)).toBe(false);

      // Restart spawns a fresh process.
      const outputs2 = collectScriptEvents(ws, "long");
      const restart = await (
        await fetch(stateUrl("restart"), { headers: AUTH, method: "POST" })
      ).json();
      expect((restart as { script: { state: string } }).script.state).toBe(
        "running"
      );
      const output2 = await waitFor(
        outputs2.outputs,
        "restarted script pid output"
      );
      const pidLine2 = output2.join("").match(/PID=(\d+)/u);
      expect(pidLine2).not.toBeNull();
      const pid2 = Number(pidLine2?.[1]);
      expect(pid2).not.toBe(pid);
      expect(isProcessAlive(pid2)).toBe(true);

      // Teardown for project delete kills the running script.
      await fetch(`${runtime.httpUrl}/projects/${project.id}`, {
        headers: AUTH,
        method: "DELETE",
      });
      await waitFor(
        (async () => {
          while (isProcessAlive(pid2)) {
            await new Promise((resolve) => setTimeout(resolve, 25));
          }
        })(),
        "child process to die after project delete"
      );
      expect(isProcessAlive(pid2)).toBe(false);
      ws.close();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("kills running scripts when the runtime scope closes (app exit)", async () => {
    const dir = makeTempDir("sakti-scripts-scope-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "scope-app");
      fs.mkdirSync(root);
      writeScriptsConfig(root, { scripts: { long: LONG_SCRIPT } });
      const { project } = await registerProject(
        runtime.httpUrl,
        root,
        "scope-app"
      );
      const workspaceId = `${project.id}:plan`;
      const ws = await openWs(`${runtime.wsUrl}?token=test-token`);
      const { outputs } = collectScriptEvents(ws, "long");
      await fetch(
        `${runtime.httpUrl}/workspaces/${encodeURIComponent(workspaceId)}/scripts/long/start`,
        { headers: AUTH, method: "POST" }
      );
      const output = await waitFor(outputs, "pid output");
      const pid = Number(output.join("").match(/PID=(\d+)/u)?.[1]);
      expect(isProcessAlive(pid)).toBe(true);

      await Effect.runPromise(Scope.close(scope, Exit.void));
      await waitFor(
        (async () => {
          while (isProcessAlive(pid)) {
            await new Promise((resolve) => setTimeout(resolve, 25));
          }
        })(),
        "child process to die after scope close"
      );
      expect(isProcessAlive(pid)).toBe(false);
      ws.close();
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("keeps scripts independent per workspace", async () => {
    const dir = makeTempDir("sakti-scripts-ws-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const rootA = path.join(dir, "ws-a");
      const rootB = path.join(dir, "ws-b");
      fs.mkdirSync(rootA);
      fs.mkdirSync(rootB);
      writeScriptsConfig(rootA, { scripts: { long: LONG_SCRIPT } });
      writeScriptsConfig(rootB, { scripts: { long: LONG_SCRIPT } });
      const projectA = await registerProject(runtime.httpUrl, rootA, "ws-a");
      const projectB = await registerProject(runtime.httpUrl, rootB, "ws-b");
      const wsA = `${projectA.project.id}:plan`;
      const wsB = `${projectB.project.id}:plan`;

      await fetch(
        `${runtime.httpUrl}/workspaces/${encodeURIComponent(wsA)}/scripts/long/start`,
        { headers: AUTH, method: "POST" }
      );
      const statesB = (await (
        await fetch(
          `${runtime.httpUrl}/workspaces/${encodeURIComponent(wsB)}/scripts`,
          { headers: AUTH }
        )
      ).json()) as WorkspaceScriptsDto;
      expect(statesB.states).toStrictEqual([{ script: "long", state: "idle" }]);

      // Stopping ws B's idle script must not touch ws A's running one.
      await fetch(
        `${runtime.httpUrl}/workspaces/${encodeURIComponent(wsB)}/scripts/long/stop`,
        { headers: AUTH, method: "POST" }
      );
      const statesA = (await (
        await fetch(
          `${runtime.httpUrl}/workspaces/${encodeURIComponent(wsA)}/scripts`,
          { headers: AUTH }
        )
      ).json()) as WorkspaceScriptsDto;
      expect(statesA.states).toStrictEqual([
        { script: "long", state: "running" },
      ]);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });
});
