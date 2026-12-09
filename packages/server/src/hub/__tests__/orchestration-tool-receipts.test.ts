import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { DatabaseSync } from "node:sqlite";

import { Effect } from "effect";
import { describe, expect, it } from "vite-plus/test";

import { openDb } from "../../db/db.ts";
import type { OpenedDb } from "../../db/db.ts";
import { OrchestrationStore } from "../../orchestration/orchestration-store.ts";
import {
  createToolCallIdRegistry,
  guardedToolName,
  withToolReceipt,
} from "../chat-hub.ts";

interface TestDb {
  readonly opened: OpenedDb;
  readonly store: OrchestrationStore;
}

/** Opens a throwaway history DB and closes it after the test body runs. */
const withDb = (fn: (db: TestDb) => void): void => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-tool-receipts-"));
  const opened = openDb(path.join(dir, "history.db"));
  try {
    fn({ opened, store: new OrchestrationStore(opened) });
  } finally {
    opened.sqlite.close();
    fs.rmSync(dir, { force: true, recursive: true });
  }
};

/** Seeds the project + Mission a run hangs off (FK targets). */
const seedMission = (sqlite: DatabaseSync): string => {
  sqlite
    .prepare("INSERT INTO projects (id, name, root_path) VALUES (?, ?, ?)")
    .run("p1", "Sakti", "/repo");
  sqlite
    .prepare(
      "INSERT INTO workspaces (id, project_id, kind, name) VALUES (?, ?, 'mission', ?)"
    )
    .run("ws-mission", "p1", "Mission");
  return "ws-mission";
};

/** One worker workspace, the FK target of the attempt `complete_task` closes. */
const seedWorkerWorkspace = (sqlite: DatabaseSync, key: string): string => {
  const id = `ws-worker-${key}`;
  sqlite
    .prepare(
      "INSERT INTO workspaces (id, project_id, kind, name, parent_workspace_id) VALUES (?, 'p1', 'worker', ?, 'ws-mission')"
    )
    .run(id, `Worker ${key}`);
  return id;
};

describe("OrchestrationStore receipts", () => {
  it("stores a receipt and replays it by (scopeId, requestId)", () => {
    withDb(({ store }) => {
      expect(store.peekReceipt({ requestId: "call-1", scopeId: "ws-1" })).toBe(
        null
      );

      store.recordReceipt({
        commandType: "complete_task",
        requestId: "call-1",
        resultJson: '{"ok":true}',
        scopeId: "ws-1",
      });

      expect(
        store.peekReceipt({ requestId: "call-1", scopeId: "ws-1" })
      ).toStrictEqual({ resultJson: '{"ok":true}' });
      expect(store.peekReceipt({ requestId: "call-2", scopeId: "ws-1" })).toBe(
        null
      );
      expect(store.peekReceipt({ requestId: "call-1", scopeId: "ws-2" })).toBe(
        null
      );
    });
  });

  it("keeps the first result when the same receipt is recorded twice", () => {
    withDb(({ store }) => {
      const receipt = { requestId: "call-1", scopeId: "ws-1" };
      store.recordReceipt({
        ...receipt,
        commandType: "complete_task",
        resultJson: '{"ok":true}',
      });
      store.recordReceipt({
        ...receipt,
        commandType: "complete_task",
        resultJson: '{"ok":false}',
      });

      expect(store.peekReceipt(receipt)).toStrictEqual({
        resultJson: '{"ok":true}',
      });
    });
  });
});

describe("withToolReceipt", () => {
  it("replays the stored result of one tool call and runs the mutation once", () => {
    withDb(({ opened, store }) => {
      const missionWorkspaceId = seedMission(opened.sqlite);
      const { run, taskIds } = store.createRunWithGraph({
        missionWorkspaceId,
        mode: "dag",
        tasks: [
          { description: "Build", key: "api", role: "worker", title: "API" },
        ],
      });
      const taskId = taskIds.get("api");
      if (taskId === undefined) {
        throw new Error("task was not created");
      }
      const attempt = store.recordAttemptStart({
        branch: "mission/api",
        taskId,
        workerWorkspaceId: seedWorkerWorkspace(opened.sqlite, "api"),
        worktreePath: "/repo/.worktrees/api",
      });

      /** The `complete_task` executor body, guarded by one ACP tool call id. */
      const completeTask = (toolCallId: string | undefined) =>
        withToolReceipt({
          commandType: "complete_task",
          ledger: store,
          run: Effect.sync(() =>
            store.completeTaskAndPromote({
              attemptId: attempt.id,
              changedFiles: ["src/api.ts"],
              commitSha: "sha-api",
              summary: "api done",
              taskId,
            })
          ),
          scopeId: missionWorkspaceId,
          toolCallId,
        });

      const first = Effect.runSync(completeTask("call-1"));
      const replay = Effect.runSync(completeTask("call-1"));

      expect(replay).toStrictEqual(first);
      expect(store.getRunSnapshot(run.id)?.artifacts).toHaveLength(1);
      expect(store.countRunningAttempts(run.id)).toBe(0);
    });
  });

  it("re-executes under a different tool call id", () => {
    withDb(({ opened, store }) => {
      const missionWorkspaceId = seedMission(opened.sqlite);
      let executions = 0;
      const manageTask = (toolCallId: string | undefined) =>
        withToolReceipt({
          commandType: "manage_task",
          ledger: store,
          run: Effect.sync(() => {
            executions += 1;
            return { executions };
          }),
          scopeId: missionWorkspaceId,
          toolCallId,
        });

      expect(Effect.runSync(manageTask("call-1"))).toStrictEqual({
        executions: 1,
      });
      expect(Effect.runSync(manageTask("call-2"))).toStrictEqual({
        executions: 2,
      });
    });
  });

  it("skips receipt handling entirely when the tool call id is missing", () => {
    withDb(({ opened, store }) => {
      const missionWorkspaceId = seedMission(opened.sqlite);
      let executions = 0;
      const messageWorker = (toolCallId: string | undefined) =>
        withToolReceipt({
          commandType: "message_worker",
          ledger: store,
          run: Effect.sync(() => {
            executions += 1;
            return { executions };
          }),
          scopeId: missionWorkspaceId,
          toolCallId,
        });

      expect(Effect.runSync(messageWorker(undefined))).toStrictEqual({
        executions: 1,
      });
      expect(Effect.runSync(messageWorker(""))).toStrictEqual({
        executions: 2,
      });
      expect(
        store.peekReceipt({ requestId: "", scopeId: missionWorkspaceId })
      ).toBe(null);
    });
  });

  it("records no receipt when the mutation fails, so a retry can run again", () => {
    withDb(({ opened, store }) => {
      const missionWorkspaceId = seedMission(opened.sqlite);
      let executions = 0;
      const manageTask = () =>
        withToolReceipt({
          commandType: "manage_task",
          ledger: store,
          run: Effect.sync((): { retried: boolean } => {
            executions += 1;
            if (executions === 1) {
              throw new Error("refused");
            }
            return { retried: true };
          }),
          scopeId: missionWorkspaceId,
          toolCallId: "call-1",
        });

      expect(() => Effect.runSync(manageTask())).toThrow("refused");
      expect(Effect.runSync(manageTask())).toStrictEqual({ retried: true });
    });
  });
});

describe("createToolCallIdRegistry", () => {
  it("claims the ACP tool call id recorded for the same tool and arguments", () => {
    const registry = createToolCallIdRegistry();
    registry.note({
      argsJson: '{"action":"cancel"}',
      toolCallId: "call-1",
      toolName: "manage_task",
      workspaceId: "ws-mission",
    });

    expect(
      registry.claim({
        argsJson: '{"action":"cancel"}',
        toolName: "manage_task",
        workspaceId: "ws-mission",
      })
    ).toBe("call-1");
    // Single use: a second executor run has no fresh ACP call to spend.
    expect(
      registry.claim({
        argsJson: '{"action":"cancel"}',
        toolName: "manage_task",
        workspaceId: "ws-mission",
      })
    ).toBeUndefined();
  });

  it("never hands a call id to a different tool, workspace, or argument set", () => {
    const registry = createToolCallIdRegistry();
    registry.note({
      argsJson: '{"action":"cancel"}',
      toolCallId: "call-1",
      toolName: "manage_task",
      workspaceId: "ws-mission",
    });

    expect(
      registry.claim({
        argsJson: '{"action":"retry"}',
        toolName: "manage_task",
        workspaceId: "ws-mission",
      })
    ).toBeUndefined();
    expect(
      registry.claim({
        argsJson: '{"action":"cancel"}',
        toolName: "manage_task",
        workspaceId: "ws-other",
      })
    ).toBeUndefined();
    expect(
      registry.claim({
        argsJson: '{"action":"cancel"}',
        toolName: "message_worker",
        workspaceId: "ws-mission",
      })
    ).toBeUndefined();
  });

  it("ignores read-only and non-orchestration tool calls", () => {
    const registry = createToolCallIdRegistry();
    for (const toolName of ["orchestration_status", "bash", "explore"]) {
      registry.note({
        argsJson: "{}",
        toolCallId: `call-${toolName}`,
        toolName,
        workspaceId: "ws-mission",
      });
      expect(
        registry.claim({ argsJson: "{}", toolName, workspaceId: "ws-mission" })
      ).toBeUndefined();
    }
  });
});

describe("guardedToolName", () => {
  it("recognizes the guarded tools under the harness's decorated names", () => {
    expect(guardedToolName("manage_task")).toBe("manage_task");
    expect(guardedToolName("sakti__complete_task")).toBe("complete_task");
    expect(guardedToolName("mcp.sakti.message_worker")).toBe("message_worker");
  });

  it("leaves read-only and unrelated tools unguarded", () => {
    expect(guardedToolName("orchestration_status")).toBeUndefined();
    expect(guardedToolName("launch_workers")).toBeUndefined();
    expect(guardedToolName("bash")).toBeUndefined();
  });
});

describe("turn-scoped tool call registry", () => {
  it("forgets a workspace's pending ids so a later turn cannot claim them", () => {
    const registry = createToolCallIdRegistry();
    registry.note({
      argsJson: '{"taskId":"a"}',
      toolCallId: "call-1",
      toolName: "manage_task",
      workspaceId: "mission",
    });

    registry.clear("mission");

    // A stale id would hand the next identical call a receipt whose mutation
    // already ran, replaying a cached success nobody performed.
    expect(
      registry.claim({
        argsJson: '{"taskId":"a"}',
        toolName: "manage_task",
        workspaceId: "mission",
      })
    ).toBeUndefined();
  });

  it("keeps other workspaces' pending ids", () => {
    const registry = createToolCallIdRegistry();
    registry.note({
      argsJson: '{"taskId":"a"}',
      toolCallId: "call-1",
      toolName: "manage_task",
      workspaceId: "mission-a",
    });

    registry.clear("mission-b");

    expect(
      registry.claim({
        argsJson: '{"taskId":"a"}',
        toolName: "manage_task",
        workspaceId: "mission-a",
      })
    ).toBe("call-1");
  });
});

describe("OrchestrationStore.pruneReceiptsForScope", () => {
  it("drops one workspace's receipts and leaves the others", () => {
    withDb(({ store }) => {
      store.recordReceipt({
        commandType: "manage_task",
        requestId: "call-1",
        resultJson: '{"ok":true}',
        scopeId: "mission-a",
      });
      store.recordReceipt({
        commandType: "manage_task",
        requestId: "call-2",
        resultJson: '{"ok":true}',
        scopeId: "mission-b",
      });

      expect(store.pruneReceiptsForScope("mission-a")).toBe(1);
      expect(store.peekReceipt({ requestId: "call-1", scopeId: "mission-a" })).toBeNull();
      expect(store.peekReceipt({ requestId: "call-2", scopeId: "mission-b" })).not.toBeNull();
    });
  });
});
