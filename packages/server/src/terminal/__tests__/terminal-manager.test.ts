import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { Effect, Exit, Layer, Scope } from "effect";
import { afterEach, describe, expect, it } from "vite-plus/test";

import { HistoryStore } from "../../history/history-store.ts";
import { startRuntime } from "../../runtime.ts";
import {
  type PtyProcess,
  type PtySpawner,
  TerminalManager,
} from "../terminal-manager.ts";

const makeTempDir = (): string =>
  fs.mkdtempSync(path.join(os.tmpdir(), "sakti-term-test-"));

interface FakePtyHandle {
  readonly writes: string[];
  readonly resizes: Array<{ readonly cols: number; readonly rows: number }>;
  killed: boolean;
  emitData: (data: string) => void;
  emitExit: (exitCode: number) => void;
}

const makeFakeSpawner = (): {
  readonly spawner: PtySpawner;
  readonly handles: FakePtyHandle[];
} => {
  const handles: FakePtyHandle[] = [];
  let nextPid = 4000;
  const spawner: PtySpawner = () => {
    const dataListeners = new Set<(data: string) => void>();
    const exitListeners = new Set<
      (event: { exitCode: number; signal?: number }) => void
    >();
    const handle: FakePtyHandle = {
      emitData: (data) => {
        for (const listener of dataListeners) {
          listener(data);
        }
      },
      emitExit: (exitCode) => {
        for (const listener of exitListeners) {
          listener({ exitCode });
        }
      },
      killed: false,
      resizes: [],
      writes: [],
    };
    handles.push(handle);
    const pty: PtyProcess = {
      kill: () => {
        handle.killed = true;
      },
      onData: (listener) => {
        dataListeners.add(listener);
        return {
          dispose: () => {
            dataListeners.delete(listener);
          },
        };
      },
      onExit: (listener) => {
        exitListeners.add(listener);
        return {
          dispose: () => {
            exitListeners.delete(listener);
          },
        };
      },
      pid: nextPid++,
      resize: (cols, rows) => {
        handle.resizes.push({ cols, rows });
      },
      write: (data) => {
        handle.writes.push(data);
      },
    };
    return pty;
  };
  return { handles, spawner };
};

describe("TerminalManager", () => {
  const tempDirs: string[] = [];

  afterEach(() => {
    for (const dir of tempDirs.splice(0)) {
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });

  it("spawns per-workspace terminals, buffers scrollback, handles input/resize/exit, and cleans up on killWorkspace", async () => {
    const dir = makeTempDir();
    tempDirs.push(dir);
    const repoDir = path.join(dir, "repo");
    fs.mkdirSync(repoDir);

    const { handles, spawner } = makeFakeSpawner();
    const events: unknown[] = [];
    const scope = Effect.runSync(Scope.make());

    const layer = TerminalManager.layer({ spawner }).pipe(
      Layer.provideMerge(HistoryStore.layer(path.join(dir, "history.sqlite3")))
    );
    const context = await Effect.runPromise(
      Layer.build(layer).pipe(Scope.provide(scope))
    );

    try {
      const history = Effect.runSync(
        Effect.service(HistoryStore).pipe(Effect.provide(context))
      );
      const manager = Effect.runSync(
        Effect.service(TerminalManager).pipe(Effect.provide(context))
      );

      await Effect.runPromise(
        history.seedWorkspace({
          projectId: "repo",
          projectName: "Repo",
          projectRootPath: repoDir,
          workspaceId: "repo:plan",
          workspaceKind: "plan",
          workspaceName: "Plan",
        })
      );
      const workspaceId = "repo:plan";

      const unsub = manager.onEvent((event) => {
        events.push(event);
      });

      const opened = await Effect.runPromise(
        manager.openTerminal({ cols: 100, name: "zsh", rows: 30, workspaceId })
      );
      expect(opened.workspaceId).toBe(workspaceId);
      expect(opened.cwd).toBe(repoDir);
      expect(opened.status).toBe("running");
      expect(opened.cols).toBe(100);
      expect(opened.rows).toBe(30);

      const handle = handles[0]!;
      handle.emitData("hello ");
      handle.emitData("world\r\n");

      await Effect.runPromise(manager.writeInput(opened.id, "ls -la\n"));
      expect(handle.writes).toEqual(["ls -la\n"]);

      await Effect.runPromise(manager.resize(opened.id, 120, 40));
      expect(handle.resizes).toEqual([{ cols: 120, rows: 40 }]);

      const listed = await Effect.runPromise(manager.listTerminals(workspaceId));
      expect(listed.terminals).toHaveLength(1);
      expect(listed.terminals[0]?.scrollback).toBe("hello world\r\n");

      handle.emitExit(0);
      const afterExit = await Effect.runPromise(
        manager.listTerminals(workspaceId)
      );
      expect(afterExit.terminals[0]?.status).toBe("exited");
      expect(afterExit.terminals[0]?.exitCode).toBe(0);

      await Effect.runPromise(manager.killWorkspace(workspaceId));
      const afterKill = await Effect.runPromise(
        manager.listTerminals(workspaceId)
      );
      expect(afterKill.terminals).toHaveLength(0);
      expect(events).toEqual(
        expect.arrayContaining([
          expect.objectContaining({
            data: "hello ",
            terminalId: opened.id,
            type: "terminal.output",
          }),
          expect.objectContaining({
            exitCode: 0,
            status: "exited",
            terminalId: opened.id,
            type: "terminal.status",
          }),
          expect.objectContaining({
            deleted: true,
            terminalId: opened.id,
            type: "terminal.status",
          }),
        ])
      );
      unsub();
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
    }
  });

  it("streams real node-pty output over HTTP and WebSocket through startRuntime", async () => {
    const dir = makeTempDir();
    tempDirs.push(dir);
    const repoDir = path.join(dir, "repo");
    fs.mkdirSync(repoDir);

    const scope = Effect.runSync(Scope.make());
    const runtime = await Effect.runPromise(
      startRuntime({
        dbPath: path.join(dir, "history.sqlite3"),
        token: "test-token",
      }).pipe(Scope.provide(scope))
    );

    const ws = new WebSocket(`${runtime.wsUrl}?token=test-token`);
    await new Promise<void>((resolve, reject) => {
      ws.addEventListener("open", () => resolve(), { once: true });
      ws.addEventListener("error", (event) => reject(event), { once: true });
    });

    try {
      const createdProj = await fetch(`${runtime.httpUrl}/projects`, {
        body: JSON.stringify({ rootPath: repoDir }),
        headers: {
          authorization: "Bearer test-token",
          "content-type": "application/json",
        },
        method: "POST",
      });
      expect(createdProj.status).toBe(201);
      const { project } = (await createdProj.json()) as {
        readonly project: { readonly id: string };
      };
      const workspaceId = `${project.id}:plan`;

      const received: string[] = [];
      ws.addEventListener("message", (event) => {
        const raw =
          typeof event.data === "string"
            ? event.data
            : Buffer.from(event.data as ArrayBuffer).toString("utf8");
        const msg = JSON.parse(raw) as {
          readonly type?: string;
          readonly terminalId?: string;
          readonly data?: string;
        };
        if (msg.type === "terminal.output" && typeof msg.data === "string") {
          received.push(msg.data);
        }
      });

      const openedRes = await fetch(
        `${runtime.httpUrl}/workspaces/${encodeURIComponent(workspaceId)}/terminals`,
        {
          body: JSON.stringify({ cols: 80, rows: 24 }),
          headers: {
            authorization: "Bearer test-token",
            "content-type": "application/json",
          },
          method: "POST",
        }
      );
      expect(openedRes.status).toBe(201);
      const { terminal } = (await openedRes.json()) as {
        readonly terminal: { readonly id: string; readonly status: string };
      };
      expect(terminal.status).toBe("running");

      ws.send(
        JSON.stringify({
          data: "echo __SAKTI_PTY_OK__\n",
          terminalId: terminal.id,
          type: "terminal.input",
        })
      );

      await expect
        .poll(() => received.join(""), { timeout: 5000 })
        .toContain("__SAKTI_PTY_OK__");

      const delRes = await fetch(
        `${runtime.httpUrl}/terminals/${encodeURIComponent(terminal.id)}`,
        {
          headers: { authorization: "Bearer test-token" },
          method: "DELETE",
        }
      );
      expect(delRes.status).toBe(200);
    } finally {
      ws.close();
      await Effect.runPromise(Scope.close(scope, Exit.void));
    }
  });
});
