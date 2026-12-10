import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { Effect, Exit, Fiber, Scope } from "effect";
import { describe, expect, it, vi } from "vite-plus/test";

import { openDb } from "../../db/db.ts";
import type { OpenedDb } from "../../db/db.ts";
import type { CompletionGate } from "../../hub/startup-gate.ts";
import { createCompletionGate } from "../../hub/startup-gate.ts";
import type {
  ProjectWithWorkspacesDto,
  ServerEvent,
  WorkspaceRowDto,
} from "../../protocol.ts";
import { startRuntime } from "../../runtime.ts";
import type { RuntimeHandle } from "../../runtime.ts";
import { createMissionWorktree } from "../../worktree/worktree-manager.ts";
import type { WorktreeSetupResult } from "../../worktree/worktree-setup.ts";
import type { ReapOutcome } from "../attempt-reaper.ts";
import {
  RUNNING_ATTEMPT_DEADLINE_MS,
  reapStaleAttempts,
  STARTING_ATTEMPT_DEADLINE_MS,
} from "../attempt-reaper.ts";
import { commitMissionContractChanges } from "../branch-integrator.ts";
import type { TaskEdgeInput, TaskSpecInput } from "../dag-graph.ts";
import {
  buildDbOrchestrationSnapshot,
  createDagScheduler,
  DEFAULT_MAX_CONCURRENT,
  validateDagSpec,
  validateTaskOutput,
} from "../dag-scheduler.ts";
import type {
  DagMissionContext,
  DagScheduler,
  DagSchedulerCallbacks,
} from "../dag-scheduler.ts";
import { missionWorktreeLock } from "../mission-worktree-lock.ts";
import type {
  OrchestrationAttemptRow,
  OrchestrationRunSnapshot,
  OrchestrationTaskRow,
} from "../orchestration-store.ts";
import { contractFilesOf, OrchestrationStore } from "../orchestration-store.ts";
import { StruggleWatchdog } from "../struggle-watchdog.ts";
import type { WatchdogAttemptRegistration } from "../struggle-watchdog.ts";

const HARNESS_SCRIPT_PATH = path.resolve(
  import.meta.dirname,
  "../../harness/mock-acp-harness.ts"
);
const AUTH = { authorization: "Bearer test-token" };

const git = (cwd: string, args: readonly string[]): string =>
  execFileSync("git", [...args], { cwd, encoding: "utf-8" });

const makeTempDir = (prefix: string): string =>
  fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), prefix)));

/**
 * A temp project repo with one commit, so worker worktree creation has a HEAD.
 */
const makeProjectRepo = (dir: string): string => {
  const root = path.join(dir, "repo");
  fs.mkdirSync(root);
  git(root, ["init", "-q", "-b", "main"]);
  git(root, ["config", "user.email", "test@example.com"]);
  git(root, ["config", "user.name", "Test"]);
  fs.writeFileSync(path.join(root, ".gitignore"), "node_modules\n");
  fs.writeFileSync(path.join(root, "README.md"), "root\n");
  fs.mkdirSync(path.join(root, "node_modules", "left-pad"), {
    recursive: true,
  });
  fs.writeFileSync(
    path.join(root, "node_modules", "left-pad", "index.js"),
    "module.exports = 1;\n"
  );
  git(root, ["add", "."]);
  git(root, ["commit", "-q", "-m", "init"]);
  return root;
};

interface DagSandbox {
  readonly opened: OpenedDb;
  readonly store: OrchestrationStore;
  /**
   * The scheduler with every launch-triggering command wrapped in `waitIdle`:
   * launches claim synchronously, then prepare on a forked fiber, so a caller
   * that wants the workers actually running awaits this facade.
   */
  readonly scheduler: DagScheduler;
  /** The raw scheduler: returns while launch preparation is still forked. */
  readonly preparing: DagScheduler;
  /** Resolves once no attempt is still `starting` (every prepare settled). */
  readonly waitIdle: () => Promise<void>;
  /** Attempts currently claimed but not yet dispatched to a turn. */
  readonly startingAttempts: () => number;
  readonly context: DagMissionContext;
  readonly calls: {
    readonly broadcasts: string[];
    readonly cancelled: string[];
    readonly released: string[];
    readonly reviews: string[];
    readonly started: {
      missionWorkspaceId: string;
      prompt: string;
      workerWorkspaceId: string;
    }[];
    readonly steered: { message: string; workerWorkspaceId: string }[];
    readonly setups: { worktreePath: string; ok: boolean }[];
    readonly order: string[];
    readonly wakeLeader: { missionWorkspaceId: string; prompt: string }[];
  };
  readonly snapshot: () => OrchestrationRunSnapshot | null;
  readonly dispose: () => void;
}

/** The default sandbox setup result: a successful `bun install`. */
const SUCCESS_SETUP: WorktreeSetupResult = {
  command: "bun install",
  exitCode: 0,
  ok: true,
  ran: true,
  tail: [],
};

/**
 * A real watchdog that pushes every registration onto a shared event log, so a
 * test can assert when tracking starts relative to other launch events.
 */
const makeRecordingWatchdog = (events: string[]): StruggleWatchdog => {
  const watchdog = new StruggleWatchdog();
  const register = watchdog.registerAttempt;
  Object.defineProperty(watchdog, "registerAttempt", {
    value: (registration: WatchdogAttemptRegistration): void => {
      events.push(`watchdog:register:${registration.workerWorkspaceId}`);
      register(registration);
    },
  });
  const clear = watchdog.clearAttempt;
  Object.defineProperty(watchdog, "clearAttempt", {
    value: (attemptId: string): void => {
      events.push(`watchdog:clear:${attemptId}`);
      clear(attemptId);
    },
  });
  return watchdog;
};

/** Callback replacements a test may need (slow setup, a dying turn start). */
interface DagSandboxOverrides {
  readonly releaseWorkerWorkspace?: DagSchedulerCallbacks["releaseWorkerWorkspace"];
  readonly requestVerify?: DagSchedulerCallbacks["requestVerify"];
  readonly missionContext?: DagSchedulerCallbacks["missionContext"] | undefined;
  readonly recoveryGate?: CompletionGate | undefined;
  readonly setupWorktree?: DagSchedulerCallbacks["setupWorktree"] | undefined;
  readonly startWorkerTurn?:
    | DagSchedulerCallbacks["startWorkerTurn"]
    | undefined;
  readonly watchdog?: StruggleWatchdog | undefined;
}

/**
 * A real temp git repo + mission worktree, the shared SQLite file, and a
 * `DagScheduler` whose harness callbacks are recorded instead of spawning ACP
 * workers. Everything else (worktree allocation, merges, DB writes) is real.
 */
const makeDagSandbox = (
  prefix: string,
  setupResult: WorktreeSetupResult = SUCCESS_SETUP,
  overrides: DagSandboxOverrides = {}
): DagSandbox => {
  const dir = makeTempDir(prefix);
  const root = makeProjectRepo(dir);
  const created = createMissionWorktree({
    baseBranch: "main",
    missionName: "Dag Mission",
    projectId: "proj",
    projectRootPath: root,
    takenBranches: [],
    takenSlugs: [],
    worktreesRoot: path.join(dir, "worktrees"),
  });
  if (!created.ok) {
    throw new Error(`mission worktree failed: ${created.message}`);
  }

  const opened = openDb(path.join(dir, "history.db"));
  const now = new Date().toISOString();
  const missionId = "proj:dag-mission";
  opened.sqlite
    .prepare(
      `INSERT INTO projects (id, name, root_path, default_branch, created_at, updated_at)
       VALUES (?, ?, ?, 'main', ?, ?)`
    )
    .run("proj", "Dag Project", root, now, now);
  opened.sqlite
    .prepare(
      `INSERT INTO workspaces
         (id, project_id, kind, name, branch, base_branch, worktree_path, status, phase,
          workflow, goal, harness_id, overrides_profile, verify_round, created_at, updated_at)
       VALUES (?, 'proj', 'mission', 'Dag Mission', ?, 'main', ?, 'in_progress', 'build',
               'full', 'Ship the DAG', 'vibe-acp', 0, 0, ?, ?)`
    )
    .run(missionId, created.branch, created.worktreePath, now, now);

  const store = new OrchestrationStore(opened);
  const context: DagMissionContext = {
    missionBranch: created.branch,
    missionId,
    missionWorktreePath: created.worktreePath,
    projectId: "proj",
    projectRoot: root,
  };
  const calls: DagSandbox["calls"] = {
    broadcasts: [],
    cancelled: [],
    released: [],
    reviews: [],
    started: [],
    steered: [],
    setups: [],
    order: [],
    wakeLeader: [],
  };
  const prepareScope = Effect.runSync(Scope.make());
  const recordSetup = (
    worktreePath: string,
    result: WorktreeSetupResult
  ): WorktreeSetupResult => {
    calls.setups.push({ ok: result.ok, worktreePath });
    calls.order.push(`setup:${worktreePath}`);
    return result;
  };
  const scheduler = createDagScheduler({
    callbacks: {
      broadcastOrchestration: (missionWorkspaceId) =>
        Effect.sync(() => {
          calls.broadcasts.push(missionWorkspaceId);
        }),
      cancelWorkerTurn: (workerWorkspaceId) =>
        Effect.sync(() => {
          calls.cancelled.push(workerWorkspaceId);
        }),
      missionContext:
        overrides.missionContext ??
        ((missionWorkspaceId) =>
          Effect.succeed(missionWorkspaceId === missionId ? context : null)),
      releaseWorkerWorkspace:
        overrides.releaseWorkerWorkspace ??
        ((workerWorkspaceId) =>
          Effect.sync(() => {
            calls.released.push(workerWorkspaceId);
          })),
      requestVerify:
        overrides.requestVerify ??
        ((missionWorkspaceId) =>
          Effect.sync(() => {
            calls.reviews.push(missionWorkspaceId);
            return "accepted" as const;
          })),
      setupWorktree:
        overrides.setupWorktree ??
        ((worktreePath) =>
          Effect.sync(() => recordSetup(worktreePath, setupResult))),
      startWorkerTurn:
        overrides.startWorkerTurn ??
        ((workerWorkspaceId, prompt, missionWorkspaceId) =>
          Effect.sync(() => {
            calls.started.push({
              missionWorkspaceId,
              prompt,
              workerWorkspaceId,
            });
            calls.order.push(`start:${workerWorkspaceId}`);
            return "sent" as const;
          })),
      steerWorkerTurn: (workerWorkspaceId, message) =>
        Effect.sync(() => {
          calls.steered.push({ message, workerWorkspaceId });
        }),
      wakeLeader: (missionWorkspaceId, prompt, wake) =>
        Effect.sync(() => {
          calls.wakeLeader.push({ missionWorkspaceId, prompt });
          // Mirror the hub: a wake that reached a turn marks its durable row
          // delivered, so a later boot redrive skips it.
          if (wake !== undefined) {
            store.markWakeDelivered(wake.wakeId);
          }
        }),
    },
    db: opened.db,
    prepareScope,
    recoveryGate: overrides.recoveryGate,
    store,
    watchdog: overrides.watchdog,
  });

  const startingAttempts = (): number => {
    const row = opened.sqlite
      .prepare(
        `SELECT count(*) AS count FROM orchestration_attempts WHERE status = 'starting'`
      )
      .get() as { count: number } | undefined;
    return Number(row?.count ?? 0);
  };
  const waitIdle = (timeoutMs = 20_000): Promise<void> =>
    Effect.runPromise(
      Effect.gen(function* awaitIdle() {
        const deadline = Date.now() + timeoutMs;
        while (startingAttempts() > 0) {
          if (Date.now() > deadline) {
            throw new Error("launch preparation never settled");
          }
          yield* Effect.sleep("5 millis");
        }
      })
    );
  /**
   * Awaits the launch preparation a command forked, so assertions about
   * `calls.started` / attempt statuses see the workers already dispatched.
   */
  const settleAfter = <A, E>(
    effect: Effect.Effect<A, E>
  ): Effect.Effect<A, E> =>
    Effect.gen(function* settle() {
      const value = yield* effect;
      yield* Effect.promise(() => waitIdle());
      return value;
    });
  const settled: DagScheduler = {
    ...scheduler,
    handleCompleteTask: (input) =>
      settleAfter(scheduler.handleCompleteTask(input)),
    handleManageTask: (input) => settleAfter(scheduler.handleManageTask(input)),
    handleMessageLeader: (input) =>
      settleAfter(scheduler.handleMessageLeader(input)),
    handleMessageWorker: (input) =>
      settleAfter(scheduler.handleMessageWorker(input)),
    handleWorkerTurnEndedWithoutCompletion: (workerWorkspaceId, errorText) =>
      settleAfter(
        scheduler.handleWorkerTurnEndedWithoutCompletion(
          workerWorkspaceId,
          errorText
        )
      ),
    handleReapedAttempts: (reaped) =>
      settleAfter(scheduler.handleReapedAttempts(reaped)),
    handleUserCancelledWorkerTurn: (workerWorkspaceId) =>
      settleAfter(scheduler.handleUserCancelledWorkerTurn(workerWorkspaceId)),
    recoverActiveRunsOnStartup: (epoch) =>
      settleAfter(scheduler.recoverActiveRunsOnStartup(epoch)),
    resumeRun: (missionWorkspaceId) =>
      settleAfter(scheduler.resumeRun(missionWorkspaceId)),
    startDagRun: (input) => settleAfter(scheduler.startDagRun(input)),
  };

  return {
    calls,
    context,
    dispose: () => {
      Effect.runSync(Scope.close(prepareScope, Exit.void));
      opened.sqlite.close();
    },
    opened,
    preparing: scheduler,
    scheduler: settled,
    snapshot: () => scheduler.snapshotForMission(missionId),
    startingAttempts,
    store,
    waitIdle,
  };
};

const run = <A, E>(effect: Effect.Effect<A, E>): Promise<A> =>
  Effect.runPromise(effect);

const taskByKey = (sandbox: DagSandbox, key: string): OrchestrationTaskRow => {
  const snapshot = sandbox.snapshot();
  const task = snapshot?.tasks.find((candidate) => candidate.key === key);
  if (task === undefined) {
    throw new Error(`task ${key} missing from the run`);
  }
  return task;
};

const attemptsFor = (
  sandbox: DagSandbox,
  taskId: string
): readonly OrchestrationAttemptRow[] =>
  [...(sandbox.snapshot()?.attempts ?? [])]
    .filter((attempt) => attempt.taskId === taskId)
    .sort((left, right) => left.attemptNumber - right.attemptNumber);

const workerWorkspaceIdOf = (sandbox: DagSandbox, key: string): string => {
  const attempts = attemptsFor(sandbox, taskByKey(sandbox, key).id);
  const latest = attempts.at(-1);
  if (latest === undefined) {
    throw new Error(`task ${key} has no attempt`);
  }
  return latest.workerWorkspaceId;
};

const writeAndComplete = (
  sandbox: DagSandbox,
  input: {
    readonly fileName: string;
    readonly key: string;
    readonly summary: string;
  }
): Promise<{ readonly detail: string }> =>
  Effect.gen(function* writeAndComplete() {
    const workerWorkspaceId = workerWorkspaceIdOf(sandbox, input.key);
    const attempts = attemptsFor(sandbox, taskByKey(sandbox, input.key).id);
    const worktreePath = attempts.at(-1)?.worktreePath ?? "";
    const target = path.join(worktreePath, input.fileName);
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, `export const ${input.key} = true;\n`);
    return yield* sandbox.scheduler.handleCompleteTask({
      summary: input.summary,
      workerWorkspaceId,
    });
  }).pipe(Effect.runPromise);

/** Ages a live attempt until the reaper treats it as silent. */
const ageAttemptForReap = (sandbox: DagSandbox, attemptId: string): void => {
  const silentSince = new Date(
    Date.now() - (RUNNING_ATTEMPT_DEADLINE_MS + 5000)
  ).toISOString();
  sandbox.opened.sqlite
    .prepare(
      `UPDATE orchestration_attempts
          SET status = 'running', started_at = ?, updated_at = ?, heartbeat_at = NULL
        WHERE id = ?`
    )
    .run(silentSince, silentSince, attemptId);
};

/** Runs one reap pass against the sandbox store and returns what it settled. */
const reapSilentAttempts = (sandbox: DagSandbox): ReapOutcome["reaped"] => {
  const outcome = reapStaleAttempts(sandbox.store);
  expect(outcome.reaped.length).toBeGreaterThan(0);
  return outcome.reaped;
};

const missionFileExists = (sandbox: DagSandbox, fileName: string): boolean =>
  fs.existsSync(path.join(sandbox.context.missionWorktreePath, fileName));

/**
 * Commits a `bun.lock` onto the Mission branch so a launch detects a
 * `bun install` setup for its worker worktree (the sandbox repo has no
 * lockfile, so worktree setup is otherwise never detected).
 */
const commitDetectedSetup = (sandbox: DagSandbox): void => {
  const { missionWorktreePath } = sandbox.context;
  fs.writeFileSync(
    path.join(missionWorktreePath, "bun.lock"),
    "lockfileVersion = 1\n"
  );
  git(missionWorktreePath, ["add", "bun.lock"]);
  git(missionWorktreePath, ["commit", "-q", "-m", "add bun.lock"]);
};

/** Every `progress` message body of the sandbox run, oldest first. */
const progressBodies = (sandbox: DagSandbox): readonly string[] =>
  (
    sandbox.opened.sqlite
      .prepare(
        `SELECT body FROM orchestration_messages WHERE kind = 'progress' ORDER BY rowid`
      )
      .all() as { body: string }[]
  ).map((message) => message.body);

const DIAMOND: readonly TaskSpecInput[] = [
  {
    description: "Create alpha.ts",
    key: "a",
    ownedPaths: ["alpha.ts"],
    title: "Alpha",
  },
  {
    description: "Create beta.ts",
    key: "b",
    ownedPaths: ["beta.ts"],
    title: "Beta",
  },
  {
    description: "Wire gamma.ts onto alpha/beta",
    key: "c",
    ownedPaths: ["gamma.ts"],
    title: "Gamma",
  },
];

const DIAMOND_EDGES: readonly TaskEdgeInput[] = [
  { fromKey: "a", kind: "depends_on", toKey: "c" },
  { fromKey: "b", kind: "depends_on", toKey: "c" },
];

describe("DAG spec validation", () => {
  it("rejects a cycle with the exact trace and accepts a diamond", () => {
    const cyclic = validateDagSpec(
      [
        { description: "one", key: "a", title: "A" },
        { description: "two", key: "b", title: "B" },
      ],
      [
        { fromKey: "a", toKey: "b" },
        { fromKey: "b", toKey: "a" },
      ]
    );
    expect(cyclic.ok).toBe(false);
    expect(cyclic.ok === false ? cyclic.message : "").toContain(
      "Cycle detected: a -> b -> a"
    );

    const unknownKey = validateDagSpec(
      [{ description: "one", key: "a", title: "A" }],
      [{ fromKey: "a", toKey: "ghost" }]
    );
    expect(unknownKey.ok).toBe(false);
    expect(unknownKey.ok === false ? unknownKey.message : "").toContain(
      "Unknown edge target key"
    );

    const diamond = validateDagSpec(DIAMOND, DIAMOND_EDGES);
    expect(diamond.ok).toBe(true);
    expect(
      diamond.ok ? diamond.tasks.map((task) => task.key) : []
    ).toStrictEqual(["a", "b", "c"]);
    expect(diamond.ok ? diamond.edges : []).toHaveLength(2);
  });

  it("checks complete_task output against the task outputSchemaJson", () => {
    const task: OrchestrationTaskRow = {
      createdAt: new Date().toISOString(),
      description: "d",
      failureCount: 0,
      harnessId: null,
      id: "t1",
      key: "a",
      maxRetries: 2,
      outputSchemaJson: JSON.stringify({
        properties: { files: { type: "array" }, ok: { type: "boolean" } },
        required: ["ok"],
        type: "object",
      }),
      ownedPathsJson: "[]",
      resultArtifactId: null,
      role: "worker",
      runId: "r1",
      status: "running",
      title: "A",
      todosJson: "[]",
      updatedAt: new Date().toISOString(),
    };
    expect(validateTaskOutput(task, undefined)).toContain(
      "requires outputJson"
    );
    expect(validateTaskOutput(task, {})).toContain("missing required key(s)");
    expect(validateTaskOutput(task, { ok: "yes" })).toContain("outputJson.ok");
    expect(validateTaskOutput(task, { ok: true, files: ["a.ts"] })).toBeNull();
    expect(
      validateTaskOutput({ ...task, outputSchemaJson: null }, undefined)
    ).toBeNull();
  });
});

describe("DagScheduler parallel dag run", () => {
  it("spawns parallel workers, merges branches, promotes the join, and requests the verify handoff", async () => {
    const sandbox = makeDagSandbox("sakti-dag-parallel-");
    try {
      const runRow = await run(
        sandbox.scheduler.startDagRun({
          edges: DIAMOND_EDGES,
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: DIAMOND,
        })
      );
      expect(runRow.mode).toBe("dag");
      expect(runRow.maxConcurrent).toBe(DEFAULT_MAX_CONCURRENT);
      expect(runRow.baseCommitSha).toMatch(/^[0-9a-f]{40}$/u);

      // Wave 0: both roots run at once, each in its own child worktree.
      expect(sandbox.calls.started).toHaveLength(2);
      const started = [...sandbox.calls.started].sort((left, right) =>
        left.workerWorkspaceId.localeCompare(right.workerWorkspaceId)
      );
      const workersDir = path.join(
        sandbox.context.projectRoot,
        ".sakti-worktrees",
        "workers"
      );
      const worktrees = fs.readdirSync(workersDir);
      expect(worktrees).toHaveLength(2);
      const worktreePaths = new Set(
        attemptsFor(sandbox, taskByKey(sandbox, "a").id)
          .concat(attemptsFor(sandbox, taskByKey(sandbox, "b").id))
          .map((attempt) => attempt.worktreePath)
      );
      expect(worktreePaths.size).toBe(2);
      for (const attempt of sandbox.snapshot()?.attempts ?? []) {
        expect(fs.existsSync(attempt.worktreePath)).toBe(true);
        expect(attempt.branch.startsWith("sakti/w/")).toBe(true);
        expect(attempt.status).toBe("running");
      }
      expect(started[0]?.prompt).toContain("Orchestration task");
      expect(started[0]?.prompt).toContain("message_leader");
      expect(started[0]?.prompt).toContain("complete_task");

      // Worker workspaces are real `kind: "worker"` children of the Mission.
      const workerRows = sandbox.opened.sqlite
        .prepare(
          `SELECT id, kind, parent_workspace_id, orchestration_task_id, phase, status, worktree_path
           FROM workspaces WHERE kind = 'worker' ORDER BY id`
        )
        .all() as {
        id: string;
        kind: string;
        orchestration_task_id: string;
        parent_workspace_id: string;
        phase: string;
        status: string;
        worktree_path: string;
      }[];
      expect(workerRows).toHaveLength(2);
      for (const row of workerRows) {
        expect(row.parent_workspace_id).toBe(sandbox.context.missionId);
        expect(row.phase).toBe("build");
        expect(row.status).toBe("in_progress");
        expect(row.worktree_path.length).toBeGreaterThan(0);
      }
      expect(workerRows.map((row) => row.id).sort()).toStrictEqual(
        started.map((call) => call.workerWorkspaceId).sort()
      );

      // Complete alpha: merged into the Mission branch, worktree dropped, the
      // join task stays blocked on beta.
      const alpha = await writeAndComplete(sandbox, {
        fileName: "alpha.ts",
        key: "a",
        summary: "alpha shipped",
      });
      expect(alpha.detail).toContain("merged");
      const alphaAttempt = attemptsFor(sandbox, taskByKey(sandbox, "a").id).at(
        -1
      );
      expect(alphaAttempt?.status).toBe("completed");
      expect(missionFileExists(sandbox, "alpha.ts")).toBe(true);
      expect(fs.existsSync(alphaAttempt?.worktreePath ?? "")).toBe(false);
      expect(taskByKey(sandbox, "a").status).toBe("completed");
      expect(taskByKey(sandbox, "c").status).toBe("pending");
      expect(sandbox.calls.started).toHaveLength(2);
      expect(sandbox.calls.reviews).toEqual([]);

      // Complete beta: gamma unblocks and starts with both upstream pointers.
      await writeAndComplete(sandbox, {
        fileName: "beta.ts",
        key: "b",
        summary: "beta shipped",
      });
      expect(missionFileExists(sandbox, "beta.ts")).toBe(true);
      expect(taskByKey(sandbox, "c").status).toBe("running");
      expect(sandbox.calls.started).toHaveLength(3);
      const joinPrompt = sandbox.calls.started[2]?.prompt ?? "";
      expect(joinPrompt).toContain("Upstream results you build on");
      expect(joinPrompt).toContain("alpha shipped");
      expect(joinPrompt).toContain("beta shipped");
      expect(joinPrompt).toContain("alpha.ts");

      // Complete gamma: the run is done and the Mission moves to verify.
      await writeAndComplete(sandbox, {
        fileName: "gamma.ts",
        key: "c",
        summary: "gamma wired",
      });
      expect(sandbox.snapshot()?.run.status).toBe("completed");
      expect(sandbox.snapshot()?.run.completedAt).not.toBeNull();
      expect(sandbox.calls.reviews).toEqual([sandbox.context.missionId]);
      expect(missionFileExists(sandbox, "gamma.ts")).toBe(true);

      // The Mission branch really holds three `--no-ff` merges on top of init.
      const mergeCommits = git(sandbox.context.missionWorktreePath, [
        "rev-list",
        "--count",
        "main..HEAD",
      ]);
      expect(Number(mergeCommits.trim())).toBeGreaterThanOrEqual(3);

      const projection = buildDbOrchestrationSnapshot(
        sandbox.snapshot() as OrchestrationRunSnapshot,
        {
          approval: null,
          branch: sandbox.context.missionBranch,
          goal: "Ship the DAG",
          id: sandbox.context.missionId,
          phase: "verify",
          verifyRound: 0,
          specSummary: null,
          status: "in_review",
        }
      );
      expect(projection.mode).toBe("dag");
      expect(projection.phase).toBe("verify");
      expect(projection.nodes).toHaveLength(3);
      expect(projection.nodes.every((node) => node.status === "done")).toBe(
        true
      );
      expect(projection.nodes.every((node) => node.health === "healthy")).toBe(
        true
      );
      expect(projection.edges).toHaveLength(2);
      expect(projection.edges.every((edge) => edge.state === "done")).toBe(
        true
      );
    } finally {
      sandbox.dispose();
    }
  });

  it("commits completion and delivers review before a failing worker release", async () => {
    const order: string[] = [];
    const sandbox = makeDagSandbox("sakti-release-failure-", SUCCESS_SETUP, {
      releaseWorkerWorkspace: () =>
        Effect.sync(() => {
          order.push("release");
          throw new Error("worker harness disconnected");
        }),
      requestVerify: () =>
        Effect.sync(() => {
          order.push("review");
          return "accepted" as const;
        }),
    });
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            { key: "last", title: "Last worker", description: "Ship it" },
          ],
        })
      );
      await writeAndComplete(sandbox, {
        fileName: "last.ts",
        key: "last",
        summary: "merged",
      });
      expect(order).toEqual(["review", "release"]);
      expect(sandbox.snapshot()?.run.status).toBe("completed");
      expect(sandbox.snapshot()?.artifacts).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("retains a deferred review across recovery and accepts it only once", async () => {
    let busy = true;
    const accepted: string[] = [];
    const sandbox = makeDagSandbox("sakti-deferred-review-", SUCCESS_SETUP, {
      requestVerify: (_missionId, runId) =>
        Effect.sync(() => {
          if (busy) {
            return "deferred" as const;
          }
          accepted.push(runId);
          return "accepted" as const;
        }),
    });
    try {
      const row = await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            { key: "last", title: "Last worker", description: "Ship it" },
          ],
        })
      );
      await writeAndComplete(sandbox, {
        fileName: "last.ts",
        key: "last",
        summary: "merged",
      });
      expect(sandbox.snapshot()?.run.status).toBe("completed");
      expect(accepted).toEqual([]);
      busy = false;
      await run(sandbox.scheduler.recoverActiveRunsOnStartup());
      await run(sandbox.scheduler.drainReviewHandoffs());
      expect(accepted).toEqual([]);
      expect(sandbox.snapshot()?.run.status).toBe("interrupted");
      await run(sandbox.scheduler.recoverActiveRunsOnStartup());
      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));
      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));
      expect(accepted).toEqual([row.id]);
      expect(sandbox.calls.started).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("repairs a running all-merged Mission once without dispatching workers", async () => {
    const sandbox = makeDagSandbox("sakti-review-repair-");
    try {
      const row = await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            { key: "last", title: "Last worker", description: "Ship it" },
          ],
        })
      );
      await writeAndComplete(sandbox, {
        fileName: "last.ts",
        key: "last",
        summary: "merged",
      });
      // Reconstruct the pre-migration crash window; preserve the real merge and artifact.
      sandbox.opened.sqlite
        .prepare("DELETE FROM orchestration_review_handoffs WHERE run_id = ?")
        .run(row.id);
      sandbox.opened.sqlite
        .prepare(
          "UPDATE orchestration_runs SET status = 'running', completed_at = NULL WHERE id = ?"
        )
        .run(row.id);
      sandbox.calls.reviews.length = 0;
      await run(sandbox.scheduler.recoverActiveRunsOnStartup());
      await run(sandbox.scheduler.drainReviewHandoffs());
      expect(sandbox.snapshot()?.run.status).toBe("interrupted");
      expect(sandbox.calls.reviews).toEqual([]);
      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));
      expect(sandbox.snapshot()?.run.status).toBe("completed");
      expect(sandbox.calls.reviews).toEqual([sandbox.context.missionId]);
      expect(sandbox.calls.started).toHaveLength(1);
      expect(sandbox.snapshot()?.attempts).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("runs each worker's worktree setup before its turn starts", async () => {
    const sandbox = makeDagSandbox("sakti-dag-setup-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          edges: DIAMOND_EDGES,
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: DIAMOND,
        })
      );
      expect(sandbox.calls.started).toHaveLength(2);
      expect(sandbox.calls.setups).toHaveLength(2);
      // Every worker's setup lands before its own turn starts. Spawns run
      // concurrently, so entries may interleave across workers; per worker,
      // setup must strictly precede the turn start.
      for (const attempt of sandbox.snapshot()?.attempts ?? []) {
        const setupIndex = sandbox.calls.order.indexOf(
          `setup:${attempt.worktreePath}`
        );
        const startIndex = sandbox.calls.order.indexOf(
          `start:${attempt.workerWorkspaceId}`
        );
        expect(setupIndex).toBeGreaterThanOrEqual(0);
        expect(startIndex).toBeGreaterThan(setupIndex);
      }
      const worktreePaths = new Set(
        (sandbox.snapshot()?.attempts ?? []).map(
          (attempt) => attempt.worktreePath
        )
      );
      expect(
        new Set(sandbox.calls.setups.map((call) => call.worktreePath))
      ).toEqual(worktreePaths);
      // A successful setup surfaces as its own progress line, never as a
      // failure. This repo detects no setup command, so the "running" line is
      // absent; only the outcome is recorded once per worker.
      const messages = sandbox.opened.sqlite
        .prepare(
          `SELECT body FROM orchestration_messages WHERE kind = 'progress'`
        )
        .all() as { body: string }[];
      expect(
        messages.filter((message) =>
          message.body.startsWith("worktree setup failed")
        )
      ).toHaveLength(0);
      expect(
        messages.filter((message) =>
          message.body.startsWith("worktree setup finished")
        )
      ).toHaveLength(2);
    } finally {
      sandbox.dispose();
    }
  });

  it("records a progress message when a worker's worktree setup fails", async () => {
    const sandbox = makeDagSandbox("sakti-dag-setup-fail-", {
      command: "bun install",
      exitCode: 1,
      ok: false,
      ran: true,
      tail: ["error: peer dep missing"],
    });
    try {
      await run(
        sandbox.scheduler.startDagRun({
          edges: DIAMOND_EDGES,
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: DIAMOND,
        })
      );
      // A failed setup never blocks the spawn: the worker still starts.
      expect(sandbox.calls.started).toHaveLength(2);
      const messages = sandbox.opened.sqlite
        .prepare(
          `SELECT body FROM orchestration_messages WHERE kind = 'progress'`
        )
        .all() as { body: string }[];
      const setupFailures = messages.filter((message) =>
        message.body.startsWith("worktree setup failed")
      );
      expect(setupFailures).toHaveLength(2);
      expect(setupFailures[0]?.body).toContain("error: peer dep missing");
    } finally {
      sandbox.dispose();
    }
  });
});

describe("DagScheduler claim-then-fork launches", () => {
  const INDEPENDENT: readonly TaskSpecInput[] = [
    {
      description: "Create alpha.ts",
      key: "a",
      ownedPaths: ["alpha.ts"],
      title: "Alpha",
    },
    {
      description: "Create beta.ts",
      key: "b",
      ownedPaths: ["beta.ts"],
      title: "Beta",
    },
    {
      description: "Create gamma.ts",
      key: "c",
      ownedPaths: ["gamma.ts"],
      title: "Gamma",
    },
  ];

  it("launches every ready task without waiting on a sibling's slow setup", async () => {
    const sandbox = makeDagSandbox("sakti-dag-parallel-setup-", SUCCESS_SETUP, {
      setupWorktree: () =>
        Effect.sleep("600 millis").pipe(Effect.as(SUCCESS_SETUP)),
    });
    try {
      await run(
        sandbox.preparing.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: INDEPENDENT,
        })
      );
      // Every claim committed before any install finished: three attempts are
      // `starting` while the first worktree's setup is still sleeping.
      expect(sandbox.startingAttempts()).toBe(3);
      const claimed = sandbox.snapshot()?.attempts ?? [];
      expect(claimed).toHaveLength(3);
      expect(claimed.every((attempt) => attempt.status === "starting")).toBe(
        true
      );

      await sandbox.waitIdle();
      expect(sandbox.calls.started).toHaveLength(3);
      expect(
        (sandbox.snapshot()?.attempts ?? []).every(
          (attempt) => attempt.status === "running"
        )
      ).toBe(true);
    } finally {
      sandbox.dispose();
    }
  });

  it("does not duplicate an attempt when two scheduler passes race one task", async () => {
    const sandbox = makeDagSandbox("sakti-dag-no-dupes-");
    try {
      const created = sandbox.store.createRunWithGraph({
        maxConcurrent: 4,
        missionWorkspaceId: sandbox.context.missionId,
        mode: "dag",
        tasks: [
          {
            description: "Create solo.ts",
            key: "solo",
            role: "worker",
            title: "Solo",
          },
        ],
      });
      const results = await Promise.all([
        run(sandbox.preparing.scheduleReadyTasks(created.run.id)),
        run(sandbox.preparing.scheduleReadyTasks(created.run.id)),
      ]);
      await sandbox.waitIdle();

      const taskId = created.taskIds.get("solo") ?? "";
      expect(results.flat()).toHaveLength(1);
      expect(attemptsFor(sandbox, taskId)).toHaveLength(1);
      expect(sandbox.calls.started).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("logs and settles a launch failure instead of swallowing it", async () => {
    const logs: string[] = [];
    const spy = vi
      .spyOn(console, "log")
      .mockImplementation((...args: unknown[]) => {
        const line = String(args[0]);
        if (line.includes("[dag-scheduler]")) {
          logs.push(line);
        }
      });
    const sandbox = makeDagSandbox("sakti-dag-launch-fail-", SUCCESS_SETUP, {
      startWorkerTurn: () =>
        Effect.sync((): "queued" | "sent" => {
          throw new Error("harness exploded");
        }),
    });
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 3,
              title: "Alpha",
            },
          ],
        })
      );
      const failure = attemptsFor(sandbox, taskByKey(sandbox, "a").id).at(-1);
      expect(failure?.status).toBe("failed");
      expect(failure?.failedStage).toBe("session_start");
      expect(failure?.lastError).toContain("harness exploded");
      expect(taskByKey(sandbox, "a").status).toBe("ready");
      expect(sandbox.calls.started).toHaveLength(0);
      expect(logs.some((line) => line.includes("launch"))).toBe(true);
    } finally {
      spy.mockRestore();
      sandbox.dispose();
    }
  });
});

describe("DagScheduler launch progress and watchdog timing", () => {
  const SOLO: readonly TaskSpecInput[] = [
    {
      description: "Create alpha.ts",
      key: "a",
      ownedPaths: ["alpha.ts"],
      title: "Alpha",
    },
  ];

  it("records the setup phase before a slow setup and its outcome after it", async () => {
    const sandbox = makeDagSandbox("sakti-dag-setup-progress-", SUCCESS_SETUP, {
      setupWorktree: () =>
        Effect.sleep("80 millis").pipe(Effect.as(SUCCESS_SETUP)),
    });
    try {
      commitDetectedSetup(sandbox);
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: SOLO,
        })
      );
      const bodies = progressBodies(sandbox);
      const claimed = bodies.findIndex((body) =>
        body.startsWith("claimed attempt")
      );
      const running = bodies.indexOf("worktree setup: bun install (running)");
      const finished = bodies.findIndex((body) =>
        body.startsWith("worktree setup finished")
      );
      expect(claimed).toBeGreaterThanOrEqual(0);
      expect(running).toBeGreaterThan(claimed);
      expect(finished).toBeGreaterThan(running);
      // The worker still starts after a successful setup.
      expect(sandbox.calls.started).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("registers the struggle watchdog only after the setup resolved", async () => {
    const events: string[] = [];
    const sandbox = makeDagSandbox(
      "sakti-dag-watchdog-post-dispatch-",
      SUCCESS_SETUP,
      {
        setupWorktree: (worktreePath) =>
          Effect.gen(function* slowSetup() {
            events.push(`setup:start:${worktreePath}`);
            yield* Effect.sleep("80 millis");
            events.push(`setup:end:${worktreePath}`);
            return SUCCESS_SETUP;
          }),
        startWorkerTurn: (workerWorkspaceId) =>
          Effect.sync(() => {
            events.push(`start:${workerWorkspaceId}`);
            return "sent" as const;
          }),
        watchdog: makeRecordingWatchdog(events),
      }
    );
    try {
      commitDetectedSetup(sandbox);
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: SOLO,
        })
      );
      const attempt = attemptsFor(sandbox, taskByKey(sandbox, "a").id).at(-1);
      expect(attempt?.status).toBe("running");
      const setupEnd = events.indexOf(
        `setup:end:${attempt?.worktreePath ?? ""}`
      );
      const started = events.indexOf(
        `start:${attempt?.workerWorkspaceId ?? ""}`
      );
      const registered = events.indexOf(
        `watchdog:register:${attempt?.workerWorkspaceId ?? ""}`
      );
      expect(setupEnd).toBeGreaterThanOrEqual(0);
      expect(started).toBeGreaterThan(setupEnd);
      // The inactivity clock starts at dispatch, not during a real install.
      expect(registered).toBeGreaterThan(started);
    } finally {
      sandbox.dispose();
    }
  });

  it("never registers a watchdog attempt when the first turn fails to start", async () => {
    const events: string[] = [];
    const sandbox = makeDagSandbox(
      "sakti-dag-watchdog-no-dispatch-",
      SUCCESS_SETUP,
      {
        startWorkerTurn: () =>
          Effect.sync((): "queued" | "sent" => {
            throw new Error("harness exploded");
          }),
        watchdog: makeRecordingWatchdog(events),
      }
    );
    try {
      commitDetectedSetup(sandbox);
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: SOLO,
        })
      );
      const attempt = attemptsFor(sandbox, taskByKey(sandbox, "a").id).at(-1);
      expect(attempt?.status).toBe("failed");
      // Settling an attempt the watchdog never tracked is a no-op.
      expect(events).toEqual([]);
    } finally {
      sandbox.dispose();
    }
  });
});

describe("DagScheduler worker parking", () => {
  it("parks a question, frees its slot, and resumes the worker on reply", async () => {
    const sandbox = makeDagSandbox("sakti-dag-park-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          maxConcurrent: 1,
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            { description: "Create alpha.ts", key: "a", title: "Alpha" },
            { description: "Create beta.ts", key: "b", title: "Beta" },
          ],
        })
      );
      expect(sandbox.calls.started).toHaveLength(1);
      const alphaWorkspaceId =
        sandbox.calls.started[0]?.workerWorkspaceId ?? "";
      expect(
        sandbox.store.countRunningAttempts(sandbox.snapshot()?.run.id ?? "")
      ).toBe(1);

      // `message_leader({ kind: "question" })` parks the attempt and frees the
      // single concurrency slot, so beta starts while alpha waits.
      const parked = await run(
        sandbox.scheduler.handleMessageLeader({
          kind: "question",
          message: "Should alpha export a factory or a constant?",
          workerWorkspaceId: alphaWorkspaceId,
        })
      );
      expect(parked.taskStatus).toBe("parked");
      expect(taskByKey(sandbox, "a").status).toBe("parked");
      // Only beta holds a slot now: the parked attempt stopped counting, which
      // is what let the second root start under `maxConcurrent: 1`.
      expect(
        sandbox.store.countRunningAttempts(sandbox.snapshot()?.run.id ?? "")
      ).toBe(1);
      expect(attemptsFor(sandbox, taskByKey(sandbox, "a").id)[0]?.status).toBe(
        "parked"
      );
      expect(sandbox.calls.wakeLeader).toHaveLength(1);
      expect(sandbox.calls.wakeLeader[0]?.prompt).toContain(
        "factory or a constant"
      );
      expect(sandbox.calls.started).toHaveLength(2);
      expect(taskByKey(sandbox, "b").status).toBe("running");
      const questionMessages = (sandbox.snapshot()?.messages ?? []).filter(
        (message) => message.kind === "question"
      );
      expect(questionMessages).toHaveLength(1);
      expect(questionMessages[0]?.sender).toBe("worker");

      // `message_worker({ mode: "reply" })` resumes the parked worker in place.
      const resumed = await run(
        sandbox.scheduler.handleMessageWorker({
          message: "Use a factory.",
          missionId: sandbox.context.missionId,
          mode: "reply",
          taskId: "a",
        })
      );
      expect(resumed.taskStatus).toBe("running");
      expect(taskByKey(sandbox, "a").status).toBe("running");
      expect(sandbox.calls.started).toHaveLength(3);
      expect(sandbox.calls.started[2]?.workerWorkspaceId).toBe(
        alphaWorkspaceId
      );
      expect(sandbox.calls.started[2]?.prompt).toContain("Use a factory.");
      expect(
        sandbox.store.countRunningAttempts(sandbox.snapshot()?.run.id ?? "")
      ).toBe(2);
      const replyMessages = (sandbox.snapshot()?.messages ?? []).filter(
        (message) => message.kind === "reply"
      );
      expect(replyMessages).toHaveLength(1);
      expect(replyMessages[0]?.body).toBe("Use a factory.");
    } finally {
      sandbox.dispose();
    }
  });
});

describe("DagScheduler reap consequences", () => {
  it("stops the harness, releases the workspace, records the death and reschedules", async () => {
    const events: string[] = [];
    const sandbox = makeDagSandbox("sakti-dag-reap-", SUCCESS_SETUP, {
      watchdog: makeRecordingWatchdog(events),
    });
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      expect(sandbox.calls.started).toHaveLength(1);
      const attempt = attemptsFor(sandbox, taskByKey(sandbox, "a").id).at(0);
      if (attempt === undefined) {
        throw new Error("the launch never recorded an attempt");
      }
      ageAttemptForReap(sandbox, attempt.id);
      const broadcastsBefore = sandbox.calls.broadcasts.length;

      await run(
        sandbox.scheduler.handleReapedAttempts(reapSilentAttempts(sandbox))
      );

      // The settled row alone changes nothing an operator can see; each of
      // these is a consequence the reap owes the run.
      expect(sandbox.calls.cancelled).toContain(attempt.workerWorkspaceId);
      expect(sandbox.calls.released).toContain(attempt.workerWorkspaceId);
      expect(events).toContain(`watchdog:clear:${attempt.id}`);
      expect(
        progressBodies(sandbox).some((body) =>
          /attempt #1 reaped: no worker activity for \d+s/u.test(body)
        )
      ).toBe(true);
      expect(sandbox.calls.broadcasts.length).toBeGreaterThan(broadcastsBefore);
      // The task was `ready` again and the slot was free, so a fresh worker
      // starts without anyone touching the run.
      expect(attemptsFor(sandbox, taskByKey(sandbox, "a").id)).toHaveLength(2);
      expect(sandbox.calls.started).toHaveLength(2);
      expect(taskByKey(sandbox, "a").status).toBe("running");
    } finally {
      sandbox.dispose();
    }
  });

  it("wakes the Leader when the freed task cannot relaunch", async () => {
    let contextBroken = false;
    let liveContext: DagMissionContext | null = null;
    const sandbox = makeDagSandbox("sakti-dag-reap-wedged-", SUCCESS_SETUP, {
      missionContext: (missionWorkspaceId) =>
        Effect.sync(() =>
          contextBroken || missionWorkspaceId !== liveContext?.missionId
            ? null
            : liveContext
        ),
    });
    liveContext = sandbox.context;
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const attempt = attemptsFor(sandbox, taskByKey(sandbox, "a").id).at(0);
      if (attempt === undefined) {
        throw new Error("the launch never recorded an attempt");
      }
      ageAttemptForReap(sandbox, attempt.id);
      const reaped = reapSilentAttempts(sandbox);
      expect(sandbox.calls.wakeLeader).toHaveLength(0);

      // Recovery cannot relaunch: the task stays `ready` with no worker, which
      // is exactly the silent stall the Leader has to hear about.
      contextBroken = true;
      await run(sandbox.scheduler.handleReapedAttempts(reaped));

      expect(taskByKey(sandbox, "a").status).toBe("ready");
      expect(sandbox.calls.started).toHaveLength(1);
      expect(sandbox.calls.wakeLeader).toHaveLength(1);
      expect(sandbox.calls.wakeLeader[0]?.prompt).toContain("lost its worker");
      expect(sandbox.calls.wakeLeader[0]?.prompt).toContain("`a`");
    } finally {
      sandbox.dispose();
    }
  });

  it("does not wake the Leader for a run that is no longer schedulable", async () => {
    const sandbox = makeDagSandbox("sakti-dag-reap-settled-run-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const attempt = attemptsFor(sandbox, taskByKey(sandbox, "a").id).at(0);
      if (attempt === undefined) {
        throw new Error("the launch never recorded an attempt");
      }
      ageAttemptForReap(sandbox, attempt.id);
      const reaped = reapSilentAttempts(sandbox);
      sandbox.opened.sqlite
        .prepare("UPDATE orchestration_runs SET status = 'completed'")
        .run();

      await run(sandbox.scheduler.handleReapedAttempts(reaped));

      expect(sandbox.calls.wakeLeader).toHaveLength(0);
      expect(sandbox.calls.started).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });
});

describe("DagScheduler turn-stop circuit breaker", () => {
  it("retries a worker that ends its turn without reporting and breaks after three strikes", async () => {
    const sandbox = makeDagSandbox("sakti-dag-strikes-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          maxConcurrent: 1,
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 3,
              title: "Alpha",
            },
          ],
        })
      );
      const task = taskByKey(sandbox, "a");
      expect(sandbox.calls.started).toHaveLength(1);
      expect(task.status).toBe("running");

      // Strike 1 and 2: the attempt fails, the task returns to `ready`, and a
      // fresh attempt is spawned in a new worktree.
      for (const expectedAttempts of [2, 3]) {
        const workerWorkspaceId = workerWorkspaceIdOf(sandbox, "a");
        await run(
          sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
            workerWorkspaceId,
            "turn ended without reporting"
          )
        );
        expect(attemptsFor(sandbox, taskByKey(sandbox, "a").id)).toHaveLength(
          expectedAttempts
        );
        expect(sandbox.calls.started).toHaveLength(expectedAttempts);
        expect(taskByKey(sandbox, "a").status).toBe("running");
        expect(sandbox.calls.released).toContain(workerWorkspaceId);
      }
      expect(sandbox.calls.wakeLeader).toHaveLength(0);

      // Strike 3 trips the circuit breaker: the task is failed and the Leader
      // is woken with the failure context instead of another spawn.
      const lastWorkerWorkspaceId = workerWorkspaceIdOf(sandbox, "a");
      await run(
        sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
          lastWorkerWorkspaceId
        )
      );
      const failingAttempt = attemptsFor(
        sandbox,
        taskByKey(sandbox, "a").id
      ).at(-1);
      expect(failingAttempt?.status).toBe("circuit_broken");
      expect(failingAttempt?.failedStage).toBe("execution");
      expect(failingAttempt?.liveness).toBe("exited");
      expect(taskByKey(sandbox, "a").status).toBe("failed");
      expect(taskByKey(sandbox, "a").failureCount).toBe(3);
      expect(sandbox.calls.started).toHaveLength(3);
      expect(sandbox.calls.wakeLeader).toHaveLength(1);
      expect(sandbox.calls.wakeLeader[0]?.prompt).toContain(
        "Orchestration needs a decision"
      );
      expect(sandbox.calls.wakeLeader[0]?.prompt).toContain("manage_task");

      // A settled/parked/completed attempt is a no-op for the heuristic.
      await run(
        sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
          lastWorkerWorkspaceId
        )
      );
      expect(sandbox.calls.wakeLeader).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("startup recovery parks restart-broken tasks without waking the Leader", async () => {
    const sandbox = makeDagSandbox("sakti-dag-startup-recovery-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 1,
              title: "Alpha",
            },
          ],
        })
      );
      expect(sandbox.calls.started).toHaveLength(1);
      expect(sandbox.calls.wakeLeader).toHaveLength(0);

      // The server restarts while the attempt is live: preserve the attempt
      // and park the run, but never wake the Leader into an automatic retry.
      await run(sandbox.scheduler.recoverActiveRunsOnStartup());

      expect(newestAttempt(sandbox, "a").status).toBe("interrupted");
      expect(taskByKey(sandbox, "a").status).toBe("running");
      expect(sandbox.snapshot()?.run.status).toBe("interrupted");
      expect(sandbox.calls.started).toHaveLength(1);
      expect(sandbox.calls.wakeLeader).toHaveLength(0);
      const restartNotes = (sandbox.snapshot()?.messages ?? []).filter(
        (message) =>
          message.kind === "progress" && message.body.includes("app restarted")
      );
      expect(restartNotes).toHaveLength(1);
      expect(restartNotes[0]?.body).toContain("`a`");
    } finally {
      sandbox.dispose();
    }
  });

  it("startup recovery preserves retry budget and waits for Resume All", async () => {
    const sandbox = makeDagSandbox("sakti-dag-startup-wedge-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 3,
              title: "Alpha",
            },
          ],
        })
      );
      expect(sandbox.calls.started).toHaveLength(1);

      // The server restarts while the attempt is live. The attempt keeps its
      // identity and worktree; only Resume All may move it again.
      await run(sandbox.scheduler.recoverActiveRunsOnStartup());

      const task = taskByKey(sandbox, "a");
      expect(newestAttempt(sandbox, "a").status).toBe("interrupted");
      expect(task.status).toBe("running");
      expect(task.failureCount).toBe(0);
      expect(sandbox.snapshot()?.run.status).toBe("interrupted");
      expect(sandbox.calls.started).toHaveLength(1);
      expect(sandbox.calls.wakeLeader).toHaveLength(0);
      const restartNotes = (sandbox.snapshot()?.messages ?? []).filter(
        (message) =>
          message.kind === "progress" && message.body.includes("app restarted")
      );
      expect(restartNotes).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("revives a wedged run on resume: failed tasks retry and downstream work unblocks", async () => {
    const sandbox = makeDagSandbox("sakti-dag-resume-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          edges: [{ fromKey: "a", kind: "depends_on", toKey: "b" }],
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 3,
              title: "Alpha",
            },
            { description: "Create beta.ts", key: "b", title: "Beta" },
          ],
        })
      );
      expect(sandbox.calls.started).toHaveLength(1);

      // Trip the breaker on alpha: the run wedges with a failed task and a
      // pending downstream task that can never be scheduled.
      for (const expectedAttempts of [2, 3, 3]) {
        await run(
          sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
            workerWorkspaceIdOf(sandbox, "a")
          )
        );
        expect(attemptsFor(sandbox, taskByKey(sandbox, "a").id)).toHaveLength(
          expectedAttempts
        );
      }
      expect(taskByKey(sandbox, "a").status).toBe("failed");
      expect(taskByKey(sandbox, "b").status).toBe("pending");

      // `resumeRun` (workspace.resume) resets the failed task and respawns it.
      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));
      expect(taskByKey(sandbox, "a").status).toBe("running");
      expect(taskByKey(sandbox, "a").failureCount).toBe(0);
      expect(sandbox.calls.started).toHaveLength(4);
      expect(taskByKey(sandbox, "b").status).toBe("pending");

      // The fresh attempt completes, beta unblocks, and the run hands off.
      await writeAndComplete(sandbox, {
        fileName: "alpha.ts",
        key: "a",
        summary: "alpha shipped",
      });
      expect(taskByKey(sandbox, "b").status).toBe("running");
      await writeAndComplete(sandbox, {
        fileName: "beta.ts",
        key: "b",
        summary: "beta shipped",
      });
      expect(sandbox.calls.reviews).toEqual([sandbox.context.missionId]);

      // A completed run no-ops on a second resume.
      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));
      expect(sandbox.calls.started).toHaveLength(5);
    } finally {
      sandbox.dispose();
    }
  });
});

describe("DagScheduler epoch-fenced startup recovery", () => {
  it("preserves a parked attempt on restart until the human resumes", async () => {
    const sandbox = makeDagSandbox("sakti-dag-startup-parked-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      expect(sandbox.calls.started).toHaveLength(1);

      // The worker parks on a question; its harness cannot survive the restart
      // that follows, so the attempt must settle and the task must come back.
      await run(
        sandbox.scheduler.handleMessageLeader({
          kind: "question",
          message: "Should alpha export a factory or a constant?",
          workerWorkspaceId: workerWorkspaceIdOf(sandbox, "a"),
        })
      );
      expect(taskByKey(sandbox, "a").status).toBe("parked");

      await run(sandbox.scheduler.recoverActiveRunsOnStartup());

      const parkedAttempt = attemptsFor(sandbox, taskByKey(sandbox, "a").id).at(
        -1
      );
      // The attempt keeps its identity and question; recovery never respawns.
      expect(parkedAttempt?.status).toBe("interrupted");
      expect(parkedAttempt?.lastError).toContain("awaited a reply");
      expect(taskByKey(sandbox, "a").status).toBe("parked");
      expect(taskByKey(sandbox, "a").failureCount).toBe(0);
      expect(sandbox.snapshot()?.run.status).toBe("interrupted");
      expect(
        progressBodies(sandbox).some((body) =>
          body.includes("press Resume All")
        )
      ).toBe(true);
      expect(sandbox.calls.started).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("keeps an attempt that carries the boot epoch it just stamped", async () => {
    const sandbox = makeDagSandbox("sakti-dag-startup-same-epoch-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const attempt = attemptsFor(sandbox, taskByKey(sandbox, "a").id).at(-1);
      sandbox.opened.sqlite
        .prepare(
          "UPDATE orchestration_attempts SET runtime_epoch = ? WHERE id = ?"
        )
        .run("epoch-under-test", attempt?.id ?? "");

      await run(
        sandbox.preparing.recoverActiveRunsOnStartup("epoch-under-test")
      );
      await sandbox.waitIdle();

      expect(sandbox.store.currentRuntimeEpoch()).toBe("epoch-under-test");
      // This process started it, so its harness cannot be an orphan of a
      // previous boot: recovery reports the ambiguity and leaves it running.
      const keptAttempt = attemptsFor(sandbox, taskByKey(sandbox, "a").id).at(
        -1
      );
      expect(keptAttempt?.status).toBe("running");
      expect(keptAttempt?.liveness).toBe("unverifiable");
    } finally {
      sandbox.dispose();
    }
  });
});

describe("DagScheduler durable leader wakes", () => {
  /** Wake rows of a sandbox run, oldest first, as the store would redrive them. */
  const wakeRows = (
    sandbox: DagSandbox,
    runId: string
  ): readonly { body: string; deliveryState: string; id: string }[] =>
    sandbox.opened.sqlite
      .prepare(
        `SELECT body, delivery_state AS deliveryState, id FROM orchestration_messages
          WHERE run_id = ? AND metadata_json LIKE '%"wake":true%' ORDER BY created_at, rowid`
      )
      .all(runId) as { body: string; deliveryState: string; id: string }[];

  const setWakeState = (
    sandbox: DagSandbox,
    wakeId: string,
    state: string
  ): void => {
    sandbox.opened.sqlite
      .prepare(
        "UPDATE orchestration_messages SET delivery_state = ? WHERE id = ?"
      )
      .run(state, wakeId);
  };

  it("records one durable brief per escalation and marks it delivered on delivery", async () => {
    const sandbox = makeDagSandbox("sakti-dag-durable-wakes-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 1,
              title: "Alpha",
            },
            {
              description: "Create beta.ts",
              key: "b",
              maxRetries: 1,
              title: "Beta",
            },
          ],
        })
      );

      // Both workers die without reporting, each tripping its breaker.
      await run(
        sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
          workerWorkspaceIdOf(sandbox, "a")
        )
      );
      await run(
        sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
          workerWorkspaceIdOf(sandbox, "b")
        )
      );

      expect(sandbox.calls.wakeLeader).toHaveLength(2);
      const rows = wakeRows(sandbox, sandbox.snapshot()?.run.id ?? "");
      expect(rows).toHaveLength(2);
      // The sandbox hub marks delivery the way ChatHub does.
      expect(rows.map((row) => row.deliveryState)).toEqual([
        "delivered",
        "delivered",
      ]);
      expect(rows[0]?.body).toContain("Orchestration needs a decision");
      expect(rows[1]?.body).toContain("Orchestration needs a decision");
    } finally {
      sandbox.dispose();
    }
  });

  it("redrives only undelivered briefs at boot, bounded and idempotent", async () => {
    const sandbox = makeDagSandbox("sakti-dag-wake-redrive-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 1,
              title: "Alpha",
            },
            {
              description: "Create beta.ts",
              key: "b",
              maxRetries: 1,
              title: "Beta",
            },
          ],
        })
      );
      await run(
        sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
          workerWorkspaceIdOf(sandbox, "a")
        )
      );
      await run(
        sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
          workerWorkspaceIdOf(sandbox, "b")
        )
      );
      const runId = sandbox.snapshot()?.run.id ?? "";
      const rows = wakeRows(sandbox, runId);
      expect(rows).toHaveLength(2);
      const wakesBefore = sandbox.calls.wakeLeader.length;

      // The previous process died before the Leader saw the second brief, while
      // the first had already been delivered.
      const undelivered = rows[1];
      if (undelivered === undefined) {
        throw new Error("expected two wake rows");
      }
      setWakeState(sandbox, undelivered.id, "pending");

      await run(sandbox.scheduler.recoverActiveRunsOnStartup());

      expect(sandbox.calls.wakeLeader).toHaveLength(wakesBefore + 1);
      expect(sandbox.calls.wakeLeader.at(-1)?.prompt).toBe(undelivered.body);
      expect(
        wakeRows(sandbox, runId).find((row) => row.id === undelivered.id)
          ?.deliveryState
      ).toBe("delivered");

      // Nothing is pending any more, so a second boot replays nothing.
      await run(sandbox.scheduler.recoverActiveRunsOnStartup());
      expect(sandbox.calls.wakeLeader).toHaveLength(wakesBefore + 1);
    } finally {
      sandbox.dispose();
    }
  });
});

describe("DagScheduler retry and resume guards", () => {
  it("names the unmet dependencies when a retried task cannot start yet", async () => {
    const sandbox = makeDagSandbox("sakti-dag-retry-deps-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          edges: [{ fromKey: "a", kind: "depends_on", toKey: "b" }],
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 1,
              title: "Alpha",
            },
            { description: "Create beta.ts", key: "b", title: "Beta" },
          ],
        })
      );
      // Alpha trips its breaker, so beta can never start.
      await run(
        sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
          workerWorkspaceIdOf(sandbox, "a")
        )
      );
      expect(taskByKey(sandbox, "a").status).toBe("failed");
      expect(taskByKey(sandbox, "b").status).toBe("pending");

      const error = await run(
        sandbox.scheduler
          .handleManageTask({
            action: "retry",
            missionId: sandbox.context.missionId,
            reason: "beta looked dead",
            taskId: "b",
          })
          .pipe(Effect.flip)
      );

      // The answer must not read as "beta is fixed": its blocker is named, so
      // the Leader retries alpha instead of retrying beta again.
      expect(error.code).toBe("invalid_input");
      expect(error.message).toContain('task "b" is "pending"');
      expect(error.message).toContain("cannot start until these complete: a");
      expect(taskByKey(sandbox, "b").status).toBe("pending");
      expect(sandbox.calls.started).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("manage_task retry and split require human Resume All on an interrupted run", async () => {
    const sandbox = makeDagSandbox("sakti-dag-interrupted-manage-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const task = taskByKey(sandbox, "a");
      await run(sandbox.scheduler.recoverActiveRunsOnStartup("epoch-manage"));
      expect(sandbox.snapshot()?.run.status).toBe("interrupted");

      const retryError = await run(
        sandbox.scheduler
          .handleManageTask({
            action: "retry",
            missionId: sandbox.context.missionId,
            taskId: task.id,
          })
          .pipe(Effect.flip)
      );
      const splitError = await run(
        sandbox.scheduler
          .handleManageTask({
            action: "split",
            missionId: sandbox.context.missionId,
            subtasks: [
              { description: "Create alpha-one.ts", key: "a1", title: "A1" },
            ],
            taskId: task.id,
          })
          .pipe(Effect.flip)
      );

      for (const error of [retryError, splitError]) {
        expect(error.code).toBe("invalid_input");
        expect(error.message).toBe(
          "run interrupted by an app restart — the human must press Resume All; it will continue this task in place"
        );
      }
      expect(taskByKey(sandbox, "a").status).toBe("running");
      expect(attemptsFor(sandbox, task.id)).toHaveLength(1);
      expect(newestAttempt(sandbox, "a").status).toBe("interrupted");
      expect(sandbox.calls.started).toHaveLength(1);
      expect(sandbox.calls.wakeLeader).toHaveLength(0);
    } finally {
      sandbox.dispose();
    }
  });

  it("manage_task retry refuses a task with a live worker and names the attempt", async () => {
    const sandbox = makeDagSandbox("sakti-dag-retry-live-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const task = taskByKey(sandbox, "a");
      expect(task.status).toBe("running");
      expect(attemptsFor(sandbox, task.id)).toHaveLength(1);

      // The Leader asks for a retry while the worker is alive: the answer must
      // name the live attempt instead of claiming a reset the scheduler never
      // performed.
      const error = await run(
        sandbox.scheduler
          .handleManageTask({
            action: "retry",
            missionId: sandbox.context.missionId,
            taskId: task.id,
          })
          .pipe(Effect.flip)
      );

      expect(error.code).toBe("invalid_input");
      expect(error.message).toContain('task "a" has a live worker');
      expect(error.message).toContain("attempt #1");
      expect(error.message).toContain("running");
      expect(taskByKey(sandbox, "a").status).toBe("running");
      expect(attemptsFor(sandbox, task.id)).toHaveLength(1);
      expect(sandbox.calls.started).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("manage_task retry still resets and respawns a genuinely failed task", async () => {
    const sandbox = makeDagSandbox("sakti-dag-retry-failed-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 1,
              title: "Alpha",
            },
          ],
        })
      );
      await run(
        sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
          workerWorkspaceIdOf(sandbox, "a")
        )
      );
      expect(taskByKey(sandbox, "a").status).toBe("failed");

      // Dead attempt: the guard must not block a legitimate retry.
      const result = await run(
        sandbox.scheduler.handleManageTask({
          action: "retry",
          missionId: sandbox.context.missionId,
          taskId: taskByKey(sandbox, "a").id,
        })
      );

      expect(result).toMatchObject({
        detail: "task reset to ready",
        taskStatus: "ready",
      });
      expect(taskByKey(sandbox, "a").failureCount).toBe(0);
      expect(taskByKey(sandbox, "a").status).toBe("running");
      expect(attemptsFor(sandbox, taskByKey(sandbox, "a").id)).toHaveLength(2);
      expect(sandbox.calls.started).toHaveLength(2);
    } finally {
      sandbox.dispose();
    }
  });

  it("manage_task retry refuses a parked task and names the reply alternative", async () => {
    const sandbox = makeDagSandbox("sakti-dag-retry-parked-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const task = taskByKey(sandbox, "a");
      // The worker asks its Leader a question: alive, idle, waiting on a reply.
      await run(
        sandbox.scheduler.handleMessageLeader({
          kind: "question",
          message: "which API shape?",
          workerWorkspaceId: workerWorkspaceIdOf(sandbox, "a"),
        })
      );
      expect(taskByKey(sandbox, "a").status).toBe("parked");

      const error = await run(
        sandbox.scheduler
          .handleManageTask({
            action: "retry",
            missionId: sandbox.context.missionId,
            taskId: task.id,
          })
          .pipe(Effect.flip)
      );

      // A parked worker is alive: retrying it would spawn a second harness. The
      // refusal has to name the attempt and the action that actually helps.
      expect(error.code).toBe("invalid_input");
      expect(error.message).toContain('task "a" has a live worker');
      expect(error.message).toContain("attempt #1");
      expect(error.message).toContain("parked");
      expect(error.message).toContain("message_worker");
      expect(taskByKey(sandbox, "a").status).toBe("parked");
      expect(attemptsFor(sandbox, task.id)).toHaveLength(1);
      expect(sandbox.calls.started).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("manage_task retry refuses a completed task and names its status", async () => {
    const sandbox = makeDagSandbox("sakti-dag-retry-completed-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      await writeAndComplete(sandbox, {
        fileName: "alpha.ts",
        key: "a",
        summary: "Alpha done",
      });
      expect(taskByKey(sandbox, "a").status).toBe("completed");

      const error = await run(
        sandbox.scheduler
          .handleManageTask({
            action: "retry",
            missionId: sandbox.context.missionId,
            taskId: taskByKey(sandbox, "a").id,
          })
          .pipe(Effect.flip)
      );

      // Re-opening a merged slice would re-launch work whose branch is already
      // on the Mission branch: the refusal must say which status blocked it.
      expect(error.code).toBe("invalid_input");
      expect(error.message).toContain('task "a" is "completed"');
      expect(taskByKey(sandbox, "a").status).toBe("completed");
      expect(attemptsFor(sandbox, taskByKey(sandbox, "a").id)).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("resume resets only dead tasks and never races a live worker", async () => {
    const sandbox = makeDagSandbox("sakti-dag-resume-live-");
    const logs: string[] = [];
    const spy = vi.spyOn(console, "log").mockImplementation((...args) => {
      if (String(args[0]).startsWith("[dag-scheduler]")) {
        logs.push(String(args[0]));
      }
    });
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 1,
              title: "Alpha",
            },
            { description: "Create beta.ts", key: "b", title: "Beta" },
            { description: "Create gamma.ts", key: "c", title: "Gamma" },
          ],
        })
      );
      expect(sandbox.calls.started).toHaveLength(3);

      // `a`'s worker dies: its attempt settles and the task goes `failed`.
      await run(
        sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
          workerWorkspaceIdOf(sandbox, "a")
        )
      );
      expect(taskByKey(sandbox, "a").status).toBe("failed");
      expect(taskByKey(sandbox, "b").status).toBe("running");

      // `c` keeps a live worker while its row reads `failed` — the state a
      // resume racing a settlement would see. Resume must leave it alone.
      sandbox.opened.sqlite
        .prepare(
          "UPDATE orchestration_tasks SET status = 'failed' WHERE id = ?"
        )
        .run(taskByKey(sandbox, "c").id);
      const liveAttemptBefore = attemptsFor(
        sandbox,
        taskByKey(sandbox, "c").id
      );

      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));

      // The dead task is reset and respawned.
      expect(taskByKey(sandbox, "a").failureCount).toBe(0);
      expect(taskByKey(sandbox, "a").status).toBe("running");
      expect(attemptsFor(sandbox, taskByKey(sandbox, "a").id)).toHaveLength(2);
      // The live workers are untouched: no extra attempt, no status rewrite.
      expect(taskByKey(sandbox, "b").status).toBe("running");
      expect(attemptsFor(sandbox, taskByKey(sandbox, "b").id)).toHaveLength(1);
      expect(liveAttemptBefore).toHaveLength(1);
      expect(attemptsFor(sandbox, taskByKey(sandbox, "c").id)).toHaveLength(1);
      expect(taskByKey(sandbox, "c").status).toBe("failed");
      expect(logs).toContain("[dag-scheduler] run.resume.skipped");
      expect(sandbox.calls.started).toHaveLength(4);
    } finally {
      spy.mockRestore();
      sandbox.dispose();
    }
  });

  it("serializes concurrent resumes for the same mission", async () => {
    const order: string[] = [];
    let missionContext: DagMissionContext | null = null;
    const sandbox = makeDagSandbox("sakti-dag-resume-lock-", SUCCESS_SETUP, {
      // A resume holds its Mission key across this call: overlapping resumes
      // would interleave enter/exit markers, a serialized pair never does.
      missionContext: (missionWorkspaceId) =>
        Effect.gen(function* slowMissionContext() {
          order.push(`enter:${missionWorkspaceId}`);
          yield* Effect.sleep("20 millis");
          order.push(`exit:${missionWorkspaceId}`);
          return missionContext !== null &&
            missionWorkspaceId === missionContext.missionId
            ? missionContext
            : null;
        }),
    });
    missionContext = sandbox.context;
    const { missionId } = sandbox.context;
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      order.length = 0;

      await Promise.all([
        run(sandbox.scheduler.resumeRun(missionId)),
        run(sandbox.scheduler.resumeRun(missionId)),
      ]);

      expect(order).toEqual([
        `enter:${missionId}`,
        `exit:${missionId}`,
        `enter:${missionId}`,
        `exit:${missionId}`,
      ]);
      expect(attemptsFor(sandbox, taskByKey(sandbox, "a").id)).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });
});

/** Mission snapshot input for the Orchestrator projection in these tests. */
const missionSnapshotInput = (
  sandbox: DagSandbox,
  phase: "build" | "verify"
): Parameters<typeof buildDbOrchestrationSnapshot>[1] => ({
  approval: null,
  branch: sandbox.context.missionBranch,
  goal: "Ship the DAG",
  id: sandbox.context.missionId,
  phase,
  verifyRound: 0,
  specSummary: null,
  status: phase === "verify" ? "in_review" : "in_progress",
});

const failingCommand = (errorText: string) => ({
  errorText,
  status: "failed" as const,
  toolKind: "execute",
  toolName: "bash",
});

describe("DagScheduler struggle watchdog", () => {
  it("alerts after three failing commands, wakes the leader, and a steer resets the attempt", async () => {
    const sandbox = makeDagSandbox("sakti-dag-watchdog-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          maxConcurrent: 1,
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create src/a.ts", key: "a", title: "Alpha" }],
        })
      );
      const workerWorkspaceId = workerWorkspaceIdOf(sandbox, "a");
      const taskId = taskByKey(sandbox, "a").id;

      // Two failures stay under the threshold: no alert, no leader wake.
      await run(
        sandbox.scheduler.handleWatchdogToolEvent(
          workerWorkspaceId,
          failingCommand("tsc: error 1")
        )
      );
      await run(
        sandbox.scheduler.handleWatchdogToolEvent(
          workerWorkspaceId,
          failingCommand("tsc: error 2")
        )
      );
      expect(sandbox.calls.wakeLeader).toHaveLength(0);
      expect(
        (sandbox.snapshot()?.messages ?? []).filter(
          (m) => m.kind === "watchdog_alert"
        )
      ).toHaveLength(0);

      // The third consecutive failure trips the watchdog.
      await run(
        sandbox.scheduler.handleWatchdogToolEvent(
          workerWorkspaceId,
          failingCommand("tsc: error 3")
        )
      );
      const alerts = (sandbox.snapshot()?.messages ?? []).filter(
        (message) => message.kind === "watchdog_alert"
      );
      expect(alerts).toHaveLength(1);
      expect(alerts[0]?.sender).toBe("watchdog");
      expect(alerts[0]?.taskId).toBe(taskId);
      expect(alerts[0]?.body).toContain("reason=consecutive_command_failures");
      const metadata = JSON.parse(alerts[0]?.metadataJson ?? "{}") as {
        reason?: string;
        recentErrors?: string[];
        outOfScopePaths?: string[];
      };
      expect(metadata.reason).toBe("consecutive_command_failures");
      expect(metadata.recentErrors).toContain("tsc: error 3");
      expect(metadata.outOfScopePaths).toStrictEqual([]);

      // The projection marks the node struggling and carries the alert text.
      const struggling = buildDbOrchestrationSnapshot(
        sandbox.snapshot() as OrchestrationRunSnapshot,
        missionSnapshotInput(sandbox, "build")
      );
      const alphaNode = struggling.nodes.find((node) => node.id === taskId);
      expect(alphaNode?.health).toBe("struggling");
      expect(alphaNode?.lastAlert).toContain(
        "reason=consecutive_command_failures"
      );

      // The Leader is woken with an intervention brief naming the task.
      expect(sandbox.calls.wakeLeader).toHaveLength(1);
      expect(sandbox.calls.wakeLeader[0]?.missionWorkspaceId).toBe(
        sandbox.context.missionId
      );
      expect(sandbox.calls.wakeLeader[0]?.prompt).toContain(
        "Intervention brief"
      );
      expect(sandbox.calls.wakeLeader[0]?.prompt).toContain(taskId);
      expect(sandbox.calls.wakeLeader[0]?.prompt).toContain(
        "consecutive_command_failures"
      );
      expect(sandbox.calls.wakeLeader[0]?.prompt).toContain('mode: "steer"');

      // `message_worker({ mode: "steer" })` steers the live turn immediately.
      const steered = await run(
        sandbox.scheduler.handleMessageWorker({
          message: "Import the shared helper instead of hand-rolling it.",
          missionId: sandbox.context.missionId,
          mode: "steer",
          taskId: "a",
        })
      );
      expect(steered.detail).toContain("steer");
      expect(steered.taskStatus).toBe("running");
      expect(sandbox.calls.steered).toHaveLength(1);
      expect(sandbox.calls.steered[0]?.workerWorkspaceId).toBe(
        workerWorkspaceId
      );
      expect(sandbox.calls.steered[0]?.message).toContain("shared helper");
      const steerMessages = (sandbox.snapshot()?.messages ?? []).filter(
        (message) => message.kind === "steer"
      );
      expect(steerMessages).toHaveLength(1);
      expect(steerMessages[0]?.sender).toBe("leader");

      // The steer clears the alert in the projection: the node is healthy and
      // its incoming edge is absent, but the task itself is no longer amber.
      const afterSteer = buildDbOrchestrationSnapshot(
        sandbox.snapshot() as OrchestrationRunSnapshot,
        missionSnapshotInput(sandbox, "build")
      );
      expect(afterSteer.nodes.find((node) => node.id === taskId)?.health).toBe(
        "healthy"
      );

      // `resetOnSteer` also grants a fresh budget: three more failures alert again.
      for (const errorText of ["boom 1", "boom 2", "boom 3"]) {
        await run(
          sandbox.scheduler.handleWatchdogToolEvent(
            workerWorkspaceId,
            failingCommand(errorText)
          )
        );
      }
      expect(
        (sandbox.snapshot()?.messages ?? []).filter(
          (m) => m.kind === "watchdog_alert"
        )
      ).toHaveLength(2);
      expect(sandbox.calls.wakeLeader).toHaveLength(2);
    } finally {
      sandbox.dispose();
    }
  });
});

const MAX_SLICES: readonly TaskSpecInput[] = [
  {
    description: "Build the alpha slice",
    key: "slice-a",
    ownedPaths: ["packages/slices"],
    title: "Slice A",
  },
  {
    description: "Build the beta slice",
    key: "slice-b",
    ownedPaths: ["packages/slices/beta.ts"],
    title: "Slice B",
  },
];

describe("DagScheduler max contract-first run", () => {
  it("appends a wire-integrate task, runs the slices concurrently, and reviews after wiring", async () => {
    const sandbox = makeDagSandbox("sakti-dag-max-");
    try {
      const runRow = await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "max",
          tasks: MAX_SLICES,
        })
      );
      expect(runRow.mode).toBe("max");

      // Both slices start at once; the appended wire task waits for them.
      const wireTask = taskByKey(sandbox, "wire-integrate");
      expect(wireTask.role).toBe("wire");
      expect(wireTask.status).toBe("pending");
      expect(sandbox.calls.started).toHaveLength(2);
      expect(
        sandbox
          .snapshot()
          ?.tasks.map((task) => task.key)
          .sort()
      ).toStrictEqual(["slice-a", "slice-b", "wire-integrate"]);
      const wireEdges = (sandbox.snapshot()?.edges ?? []).filter(
        (edge) => edge.toTaskId === wireTask.id
      );
      expect(wireEdges).toHaveLength(2);
      expect(new Set(wireEdges.map((edge) => edge.fromTaskId))).toStrictEqual(
        new Set([
          taskByKey(sandbox, "slice-a").id,
          taskByKey(sandbox, "slice-b").id,
        ])
      );

      // The overlap warning rides along in the wire task's own prompt.
      expect(wireTask.description).toContain("Owned-path overlap warning");
      expect(wireTask.description).toContain("slice-a");
      expect(wireTask.description).toContain("packages/slices");

      // Each slice merges into the Mission branch; wiring is still pending.
      await writeAndComplete(sandbox, {
        fileName: "packages/slices/alpha.ts",
        key: "slice-a",
        summary: "alpha slice shipped",
      });
      expect(missionFileExists(sandbox, "packages/slices/alpha.ts")).toBe(true);
      expect(taskByKey(sandbox, "wire-integrate").status).toBe("pending");
      expect(sandbox.calls.reviews).toEqual([]);

      await writeAndComplete(sandbox, {
        fileName: "packages/slices/beta.ts",
        key: "slice-b",
        summary: "beta slice shipped",
      });
      expect(taskByKey(sandbox, "wire-integrate").status).toBe("running");
      expect(sandbox.calls.started).toHaveLength(3);
      const wirePrompt = sandbox.calls.started[2]?.prompt ?? "";
      expect(wirePrompt).toContain("wire-integrate");
      expect(wirePrompt).toContain("Upstream results you build on");
      expect(wirePrompt).toContain("alpha slice shipped");
      expect(wirePrompt).toContain("beta slice shipped");
      // The wire worker runs in its own worktree cut from the Mission branch,
      // so it sees both merged slices.
      const wireAttempt = attemptsFor(
        sandbox,
        taskByKey(sandbox, "wire-integrate").id
      ).at(-1);
      expect(
        fs.existsSync(
          path.join(wireAttempt?.worktreePath ?? "", "packages/slices/alpha.ts")
        )
      ).toBe(true);
      expect(wirePrompt).toContain(sandbox.context.missionBranch);

      // Completing the wire task finishes the run and hands it to Review.
      await writeAndComplete(sandbox, {
        fileName: "packages/wire/index.ts",
        key: "wire-integrate",
        summary: "slices wired and typechecked",
      });
      expect(sandbox.snapshot()?.run.status).toBe("completed");
      expect(sandbox.calls.reviews).toEqual([sandbox.context.missionId]);
      expect(missionFileExists(sandbox, "packages/wire/index.ts")).toBe(true);
      expect(missionFileExists(sandbox, "packages/slices/alpha.ts")).toBe(true);
      expect(missionFileExists(sandbox, "packages/slices/beta.ts")).toBe(true);

      const projection = buildDbOrchestrationSnapshot(
        sandbox.snapshot() as OrchestrationRunSnapshot,
        missionSnapshotInput(sandbox, "verify")
      );
      expect(projection.mode).toBe("max");
      expect(projection.phase).toBe("verify");
      expect(projection.nodes).toHaveLength(3);
      expect(projection.nodes.every((node) => node.status === "done")).toBe(
        true
      );
      expect(
        projection.nodes.filter((node) => node.role === "wire")
      ).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });
});

describe("DagScheduler contract freeze context", () => {
  const CONTRACT_FILE = "src/contracts.ts";
  const CONTRACT_SUMMARY =
    "Froze the shared orchestration DTOs and the worker contract types.";
  const SPEC_FILE = ".agents/missions/dag-mission/Plan.md";
  const SLICES: readonly TaskSpecInput[] = [
    {
      description: "Create alpha.ts",
      key: "a",
      ownedPaths: ["alpha.ts"],
      title: "Alpha",
    },
    {
      description: "Create beta.ts",
      key: "b",
      ownedPaths: ["beta.ts"],
      title: "Beta",
    },
  ];

  it("cuts worker worktrees from the committed freeze and renders it in the prompt", async () => {
    const sandbox = makeDagSandbox("sakti-dag-contract-");
    try {
      // The Mission spec and the contract the Leader froze on disk, plus the
      // auto-commit a `launch_workers` call performs when the Leader forgot.
      const specPath = path.join(
        sandbox.context.missionWorktreePath,
        SPEC_FILE
      );
      fs.mkdirSync(path.dirname(specPath), { recursive: true });
      fs.writeFileSync(specPath, "# Plan\n\nShip the frozen contract.\n");
      const contractPath = path.join(
        sandbox.context.missionWorktreePath,
        CONTRACT_FILE
      );
      fs.mkdirSync(path.dirname(contractPath), { recursive: true });
      fs.writeFileSync(
        contractPath,
        "export type Frozen = { readonly id: string };\n"
      );

      const frozen = commitMissionContractChanges({
        missionBranch: sandbox.context.missionBranch,
        missionWorktreePath: sandbox.context.missionWorktreePath,
      });
      if (!frozen.ok) {
        throw new Error(frozen.message);
      }
      expect(frozen.committed).toBe(true);

      const runRow = await run(
        sandbox.scheduler.startDagRun({
          contractFiles: [CONTRACT_FILE],
          contractSummary: CONTRACT_SUMMARY,
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: SLICES,
        })
      );
      expect(runRow.contractSummary).toBe(CONTRACT_SUMMARY);
      expect(contractFilesOf(runRow)).toStrictEqual([CONTRACT_FILE]);
      expect(runRow.baseCommitSha).toBe(frozen.commitSha);

      // Every worker worktree is cut after the freeze commit, so the shared
      // interfaces exist on disk before `tsc` runs inside the slice.
      expect(sandbox.calls.started).toHaveLength(2);
      for (const attempt of sandbox.snapshot()?.attempts ?? []) {
        expect(
          fs.readFileSync(
            path.join(attempt.worktreePath, CONTRACT_FILE),
            "utf-8"
          )
        ).toContain("Frozen");
      }

      for (const call of sandbox.calls.started) {
        expect(call.prompt).toContain("## Mission spec files");
        expect(call.prompt).toContain(`\`${SPEC_FILE}\``);
        expect(call.prompt).toContain("## Frozen contract");
        expect(call.prompt).toContain(CONTRACT_SUMMARY);
        expect(call.prompt).toContain(`\`${CONTRACT_FILE}\``);
        expect(call.prompt).toContain("Do not redefine shared interfaces");
        expect(call.prompt).toContain("## Before you report");
        expect(call.prompt).toContain(
          "Run the typecheck and the tests that cover your slice"
        );
        expect(call.prompt).toContain("`complete_task`");
      }
    } finally {
      sandbox.dispose();
    }
  });

  it("no-ops a clean freeze and keeps an uncommitted contract off worker worktrees", async () => {
    const sandbox = makeDagSandbox("sakti-dag-contract-dirty-");
    try {
      const clean = commitMissionContractChanges({
        missionBranch: sandbox.context.missionBranch,
        missionWorktreePath: sandbox.context.missionWorktreePath,
      });
      if (!clean.ok) {
        throw new Error(clean.message);
      }
      expect(clean.committed).toBe(false);
      expect(clean.commitSha).toBe(
        git(sandbox.context.missionWorktreePath, ["rev-parse", "HEAD"]).trim()
      );

      // Leave the contract uncommitted: worker branches start at the old tip.
      const contractPath = path.join(
        sandbox.context.missionWorktreePath,
        CONTRACT_FILE
      );
      fs.mkdirSync(path.dirname(contractPath), { recursive: true });
      fs.writeFileSync(
        contractPath,
        "export type Frozen = { readonly id: string };\n"
      );

      await run(
        sandbox.scheduler.startDagRun({
          contractFiles: [CONTRACT_FILE],
          contractSummary: CONTRACT_SUMMARY,
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: SLICES.slice(0, 1),
        })
      );
      const attempt = sandbox.snapshot()?.attempts[0];
      expect(
        fs.existsSync(path.join(attempt?.worktreePath ?? "", CONTRACT_FILE))
      ).toBe(false);
      // The prompt still points at the freeze, because the file list is metadata.
      expect(sandbox.calls.started[0]?.prompt).toContain(
        `\`${CONTRACT_FILE}\``
      );
    } finally {
      sandbox.dispose();
    }
  });
});

describe("DagScheduler work slice todos", () => {
  const SLICE: readonly TaskSpecInput[] = [
    {
      description: "Create alpha.ts",
      key: "a",
      ownedPaths: ["alpha.ts"],
      title: "Alpha",
      todos: ["read the schema", "write the handler"],
    },
  ];

  it("renders the authored Todos in the worker prompt with update_todos guidance", async () => {
    const sandbox = makeDagSandbox("sakti-dag-todos-prompt-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: SLICE,
        })
      );

      expect(sandbox.calls.started).toHaveLength(1);
      const prompt = sandbox.calls.started[0]?.prompt ?? "";
      expect(prompt).toContain("## Todos");
      expect(prompt).toContain("1. [ ] read the schema");
      expect(prompt).toContain("2. [ ] write the handler");
      expect(prompt).toContain("update_todos({ todos })");
      expect(prompt).toContain("Unfinished");

      // A slice authored without a checklist renders no Todo section at all.
      const plain = makeDagSandbox("sakti-dag-todos-plain-");
      try {
        await run(
          plain.scheduler.startDagRun({
            missionId: plain.context.missionId,
            mode: "dag",
            tasks: [
              {
                description: "Create beta.ts",
                key: "b",
                ownedPaths: ["beta.ts"],
                title: "Beta",
              },
            ],
          })
        );
        expect(plain.calls.started[0]?.prompt ?? "").not.toContain("## Todos");
      } finally {
        plain.dispose();
      }
    } finally {
      sandbox.dispose();
    }
  });

  it("persists updateWorkerTodos, broadcasts once, and projects it on the node", async () => {
    const sandbox = makeDagSandbox("sakti-dag-todos-live-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: SLICE,
        })
      );
      const workerWorkspaceId = workerWorkspaceIdOf(sandbox, "a");
      const broadcastsBefore = sandbox.calls.broadcasts.length;

      const todos = [
        { content: "read the schema", status: "completed" as const },
        { content: "write the handler", status: "in_progress" as const },
      ];
      const persisted = await run(
        sandbox.scheduler.updateWorkerTodos({ todos, workerWorkspaceId })
      );
      expect(persisted).toStrictEqual(todos);
      expect(sandbox.calls.broadcasts.length).toBe(broadcastsBefore + 1);
      expect(sandbox.calls.broadcasts.at(-1)).toBe(sandbox.context.missionId);

      const projection = buildDbOrchestrationSnapshot(
        sandbox.snapshot() as OrchestrationRunSnapshot,
        {
          approval: null,
          branch: sandbox.context.missionBranch,
          goal: "Ship the Todos",
          id: sandbox.context.missionId,
          phase: "build",
          verifyRound: 0,
          specSummary: null,
          status: "in_progress",
        }
      );
      expect(projection.nodes[0]?.todos).toStrictEqual(todos);

      // A worker that cannot be resolved never reaches SQLite.
      await expect(
        run(
          sandbox.scheduler.updateWorkerTodos({
            todos: [],
            workerWorkspaceId: "no-such-worker",
          })
        )
      ).rejects.toThrow(/no running orchestration attempt/u);
    } finally {
      sandbox.dispose();
    }
  });

  it("completes the task even while Todos are still pending", async () => {
    const sandbox = makeDagSandbox("sakti-dag-todos-complete-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: SLICE,
        })
      );
      const workerWorkspaceId = workerWorkspaceIdOf(sandbox, "a");
      await run(
        sandbox.scheduler.updateWorkerTodos({
          todos: [
            { content: "read the schema", status: "completed" },
            { content: "write the handler", status: "pending" },
          ],
          workerWorkspaceId,
        })
      );

      const completed = await writeAndComplete(sandbox, {
        fileName: "alpha.ts",
        key: "a",
        summary: "alpha shipped with one Todo unchecked",
      });
      expect(completed.detail).toContain("merged");
      expect(taskByKey(sandbox, "a").status).toBe("completed");

      const attempt = sandbox.snapshot()?.attempts[0];
      expect(attempt?.status).toBe("completed");
      // The checklist survives completion, so the card keeps its final state.
      const stored = sandbox.snapshot()?.tasks[0];
      expect(stored?.todosJson).toContain("write the handler");
      // A finished attempt can no longer update its checklist.
      await expect(
        run(
          sandbox.scheduler.updateWorkerTodos({ todos: [], workerWorkspaceId })
        )
      ).rejects.toThrow(/no running orchestration attempt/u);
    } finally {
      sandbox.dispose();
    }
  });
});

describe("ChatHub dag approval", () => {
  const mcpPost = async (
    httpUrl: string,
    workspaceId: string,
    body: unknown
  ): Promise<{
    frame?: { result?: { content?: { text: string }[]; isError?: boolean } };
    status: number;
  }> => {
    const response = await fetch(`${httpUrl}/mcp`, {
      body: JSON.stringify(body),
      headers: {
        "content-type": "application/json",
        "x-sakti-token": "test-token",
        "x-sakti-workspace-id": workspaceId,
      },
      method: "POST",
    });
    const text = await response.text();
    return {
      frame: text.length === 0 ? undefined : JSON.parse(text),
      status: response.status,
    };
  };

  const mcpCall = async (
    httpUrl: string,
    workspaceId: string,
    name: string,
    args: Record<string, unknown>
  ): Promise<{ isError: boolean; text: string }> => {
    const { frame } = await mcpPost(httpUrl, workspaceId, {
      id: 7,
      jsonrpc: "2.0",
      method: "tools/call",
      params: { arguments: args, name },
    });
    const content = frame?.result?.content ?? [];
    return {
      isError: frame?.result?.isError === true,
      text: content.map((part) => part.text).join("\n"),
    };
  };

  const postAction = async (
    httpUrl: string,
    workspaceId: string,
    route: string,
    body?: unknown
  ): Promise<{ body: unknown; status: number }> => {
    const response = await fetch(
      `${httpUrl}/workspaces/${encodeURIComponent(workspaceId)}/${route}`,
      {
        ...(body === undefined ? {} : { body: JSON.stringify(body) }),
        headers:
          body === undefined
            ? AUTH
            : { ...AUTH, "content-type": "application/json" },
        method: "POST",
      }
    );
    const text = await response.text();
    return {
      body: text.length === 0 ? null : JSON.parse(text),
      status: response.status,
    };
  };

  const readMission = async (
    httpUrl: string,
    workspaceId: string
  ): Promise<WorkspaceRowDto> => {
    const response = await fetch(
      `${httpUrl}/workspaces/${encodeURIComponent(workspaceId)}/mission`,
      { headers: AUTH }
    );
    const body = (await response.json()) as { mission: WorkspaceRowDto };
    return body.mission;
  };

  it(
    "exposes the live run to the Leader via orchestration_status and denies workers",
    { timeout: 60_000 },
    async () => {
      const dir = makeTempDir("sakti-dag-status-tool-");
      const scope = Effect.runSync(Scope.make());
      const runtime: RuntimeHandle = await Effect.runPromise(
        startRuntime({
          dbPath: path.join(dir, "history.sqlite3"),
          harnessScriptPath: HARNESS_SCRIPT_PATH,
          token: "test-token",
        }).pipe(Scope.provide(scope))
      );
      try {
        const root = makeProjectRepo(dir);
        const registered = await fetch(`${runtime.httpUrl}/projects`, {
          body: JSON.stringify({ rootPath: root }),
          headers: { "content-type": "application/json", ...AUTH },
          method: "POST",
        });
        const { project } = (await registered.json()) as {
          project: ProjectWithWorkspacesDto;
        };
        const planId = `${project.id}:plan`;

        await mcpCall(runtime.httpUrl, planId, "create_mission", {
          goal: "Give the Leader eyes",
          name: "Status Tool",
        });
        const approved = await postAction(
          runtime.httpUrl,
          planId,
          "approve-mission"
        );
        expect(approved.status).toBe(200);
        const missionId = (approved.body as { mission: WorkspaceRowDto })
          .mission.id;

        // Before any run: the report says so, it is not an error.
        const before = await mcpCall(
          runtime.httpUrl,
          missionId,
          "orchestration_status",
          {}
        );
        expect(before.isError).toBe(false);
        expect(before.text).toContain("no active orchestration run");

        const gated = await mcpCall(
          runtime.httpUrl,
          missionId,
          "transition_mission",
          {
            specSummary: "One Work Slice.",
            tasks: [
              {
                description: "Create alpha.ts",
                key: "a",
                maxRetries: 3,
                title: "Alpha",
              },
            ],
            to: "build",
          }
        );
        expect(gated.isError).toBe(false);

        const events: ServerEvent[] = [];
        const ws = new WebSocket(`${runtime.wsUrl}?token=test-token`);
        ws.addEventListener("message", (message) => {
          events.push(JSON.parse(String(message.data)) as ServerEvent);
        });
        await new Promise<void>((resolve) => {
          ws.addEventListener("open", () => resolve(), { once: true });
        });
        const waitForCondition = (
          condition: () => boolean,
          label: string,
          timeoutMs = 30_000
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
            }, 25);
          });

        const buildApproved = await postAction(
          runtime.httpUrl,
          missionId,
          "approve-build",
          {
            mode: "dag",
          }
        );
        expect(buildApproved.status).toBe(200);

        // During the live run: the report shows the run and the running worker.
        const report = await mcpCall(
          runtime.httpUrl,
          missionId,
          "orchestration_status",
          {}
        );
        expect(report.isError).toBe(false);
        expect(report.text).toContain("`a`");
        expect(report.text).toContain("running");

        // Worker sessions must not read the Leader's status report.
        const workerNode = () => {
          for (const event of [...events].reverse()) {
            if (
              event.type !== "mission.orchestration.updated" ||
              event.workspaceId !== missionId
            ) {
              continue;
            }
            const node = event.snapshot.nodes.find(
              (candidate) => candidate.role === "worker"
            );
            if (node?.workerWorkspaceId !== undefined) {
              return node.workerWorkspaceId;
            }
          }
          return null;
        };
        await waitForCondition(
          () => workerNode() !== null,
          "worker spawns with a snapshot node"
        );
        const workerId = workerNode();
        expect(workerId).not.toBeNull();
        if (workerId !== null) {
          const denied = await mcpCall(
            runtime.httpUrl,
            workerId,
            "orchestration_status",
            {}
          );
          expect(denied.isError).toBe(true);
          expect(denied.text).toContain("not available to a worker workspace");
        }

        ws.close();
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    }
  );

  it("rejects a cyclic DAG over /mcp, persists a diamond, and rejects an unknown build mode with 400", async () => {
    const dir = makeTempDir("sakti-dag-chat-hub-");
    const scope = Effect.runSync(Scope.make());
    const runtime: RuntimeHandle = await Effect.runPromise(
      startRuntime({
        dbPath: path.join(dir, "history.sqlite3"),
        harnessScriptPath: HARNESS_SCRIPT_PATH,
        token: "test-token",
      }).pipe(Scope.provide(scope))
    );
    try {
      const root = makeProjectRepo(dir);
      const registered = await fetch(`${runtime.httpUrl}/projects`, {
        body: JSON.stringify({ rootPath: root }),
        headers: { "content-type": "application/json", ...AUTH },
        method: "POST",
      });
      const { project } = (await registered.json()) as {
        project: ProjectWithWorkspacesDto;
      };
      const planId = `${project.id}:plan`;

      await mcpCall(runtime.httpUrl, planId, "create_mission", {
        goal: "Fan the DAG out",
        name: "Dag Fanout",
      });
      const approved = await postAction(
        runtime.httpUrl,
        planId,
        "approve-mission"
      );
      expect(approved.status).toBe(200);
      const missionId = (approved.body as { mission: WorkspaceRowDto }).mission
        .id;

      // A cycle is rejected while the Mission is still specifying.
      const cyclic = await mcpCall(
        runtime.httpUrl,
        missionId,
        "transition_mission",
        {
          specSummary: "Plan the fanout.",
          tasks: [
            { description: "one", key: "a", title: "A" },
            { description: "two", key: "b", title: "B" },
          ],
          edges: [
            { fromKey: "a", toKey: "b" },
            { fromKey: "b", toKey: "a" },
          ],
          to: "build",
        }
      );
      expect(cyclic.isError).toBe(true);
      expect(cyclic.text).toContain("Cycle detected");
      const afterCycle = await readMission(runtime.httpUrl, missionId);
      expect(afterCycle.pendingApproval).toBeNull();

      // An unknown edge key is rejected the same way.
      const unknownKey = await mcpCall(
        runtime.httpUrl,
        missionId,
        "transition_mission",
        {
          specSummary: "Plan the fanout.",
          tasks: [{ description: "one", key: "a", title: "A" }],
          edges: [{ fromKey: "a", toKey: "ghost" }],
          to: "build",
        }
      );
      expect(unknownKey.isError).toBe(true);
      expect(unknownKey.text).toContain("Unknown edge target key");

      // A valid diamond is accepted and persisted on the Approve to Build gate.
      const diamond = await mcpCall(
        runtime.httpUrl,
        missionId,
        "transition_mission",
        {
          specSummary: "Plan the fanout.",
          tasks: DIAMOND,
          edges: DIAMOND_EDGES,
          to: "build",
        }
      );
      expect(diamond.isError).toBe(false);
      const gated = await readMission(runtime.httpUrl, missionId);
      expect(gated.pendingApproval).toMatchObject({
        kind: "approve_build",
        recommendedMode: "dag",
        taskCount: 3,
      });
      const tasks =
        gated.pendingApproval?.kind === "approve_build"
          ? gated.pendingApproval.tasks
          : [];
      expect(tasks?.map((task) => task.key)).toStrictEqual(["a", "b", "c"]);

      // An unknown execution mode is a 400 that leaves the gate unclaimed, so
      // `dag` can still be approved afterwards.
      const invalidMode = await postAction(
        runtime.httpUrl,
        missionId,
        "approve-build",
        {
          mode: "unknown",
        }
      );
      expect(invalidMode.status).toBe(400);
      expect(await readMission(runtime.httpUrl, missionId)).toMatchObject({
        pendingApproval: { kind: "approve_build" },
      });
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
    }
  });

  it(
    "dag workers inherit the Mission spec files committed on approve",
    { timeout: 60_000 },
    async () => {
      const dir = makeTempDir("sakti-dag-spec-inherit-");
      const scope = Effect.runSync(Scope.make());
      const runtime: RuntimeHandle = await Effect.runPromise(
        startRuntime({
          dbPath: path.join(dir, "history.sqlite3"),
          harnessScriptPath: HARNESS_SCRIPT_PATH,
          token: "test-token",
        }).pipe(Scope.provide(scope))
      );
      const events: ServerEvent[] = [];
      const waitForCondition = (
        condition: () => boolean,
        label: string,
        timeoutMs = 30_000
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
          }, 25);
        });
      try {
        const root = makeProjectRepo(dir);
        const registered = await fetch(`${runtime.httpUrl}/projects`, {
          body: JSON.stringify({ rootPath: root }),
          headers: { "content-type": "application/json", ...AUTH },
          method: "POST",
        });
        const { project } = (await registered.json()) as {
          project: ProjectWithWorkspacesDto;
        };
        const planId = `${project.id}:plan`;

        await mcpCall(runtime.httpUrl, planId, "create_mission", {
          goal: "Carry the spec to workers",
          name: "Spec Inherit",
        });
        const approved = await postAction(
          runtime.httpUrl,
          planId,
          "approve-mission"
        );
        expect(approved.status).toBe(200);
        const { mission } = approved.body as { mission: WorkspaceRowDto };
        const missionId = mission.id;
        expect(mission.worktreePath).not.toBeNull();
        expect(mission.branch).not.toBeNull();
        const missionWorktreePath = mission.worktreePath as string;
        const missionBranch = mission.branch as string;
        const missionSlug = missionId.slice(missionId.indexOf(":") + 1);
        const specDirRelative = `.agents/missions/${missionSlug}`;

        // Specify leaves the spec files untracked in the Mission worktree.
        const specDir = path.join(
          missionWorktreePath,
          ".agents",
          "missions",
          missionSlug
        );
        fs.mkdirSync(specDir, { recursive: true });
        fs.writeFileSync(
          path.join(specDir, "spec.md"),
          "# Spec\n\nInherited by workers.\n"
        );

        const gated = await mcpCall(
          runtime.httpUrl,
          missionId,
          "transition_mission",
          {
            specSummary: "One Work Slice.",
            tasks: [
              {
                description: "Create alpha.ts",
                key: "a",
                maxRetries: 3,
                title: "Alpha",
              },
            ],
            to: "build",
          }
        );
        expect(gated.isError).toBe(false);
        const buildApproved = await postAction(
          runtime.httpUrl,
          missionId,
          "approve-build",
          {
            mode: "dag",
          }
        );
        expect(buildApproved.status).toBe(200);

        // Approving the DAG commits the spec dir to the Mission branch.
        expect(
          git(root, ["ls-tree", "-r", "--name-only", missionBranch])
        ).toContain(`${specDirRelative}/spec.md`);

        const ws = new WebSocket(`${runtime.wsUrl}?token=test-token`);
        ws.addEventListener("message", (message) => {
          events.push(JSON.parse(String(message.data)) as ServerEvent);
        });
        await new Promise<void>((resolve) => {
          ws.addEventListener("open", () => resolve(), { once: true });
        });

        const orchestrationEvents = (): Extract<
          ServerEvent,
          { type: "mission.orchestration.updated" }
        >[] =>
          events.filter(
            (
              event
            ): event is Extract<
              ServerEvent,
              { type: "mission.orchestration.updated" }
            > =>
              event.type === "mission.orchestration.updated" &&
              event.workspaceId === missionId
          );
        await waitForCondition(
          () =>
            orchestrationEvents().some((event) =>
              event.snapshot.nodes.some(
                (node) => node.role === "worker" && node.status === "active"
              )
            ),
          "worker spawn"
        );

        // Every cut worker worktree starts with the spec on disk.
        const workersRoot = path.join(root, ".sakti-worktrees", "workers");
        const workerDirs = fs
          .readdirSync(workersRoot)
          .map((entry) => path.join(workersRoot, entry))
          .filter((candidate) => fs.statSync(candidate).isDirectory());
        expect(workerDirs.length).toBeGreaterThan(0);
        for (const workerDir of workerDirs) {
          expect(
            fs.existsSync(path.join(workerDir, specDirRelative, "spec.md"))
          ).toBe(true);
        }

        ws.close();
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    }
  );

  it(
    "workspace.resume with the Mission id revives a wedged DAG run",
    { timeout: 60_000 },
    async () => {
      const dir = makeTempDir("sakti-dag-wedge-resume-");
      const scope = Effect.runSync(Scope.make());
      const runtime: RuntimeHandle = await Effect.runPromise(
        startRuntime({
          dbPath: path.join(dir, "history.sqlite3"),
          harnessScriptPath: HARNESS_SCRIPT_PATH,
          token: "test-token",
        }).pipe(Scope.provide(scope))
      );
      const events: ServerEvent[] = [];
      const waitForCondition = (
        condition: () => boolean,
        label: string,
        timeoutMs = 30_000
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
          }, 25);
        });
      try {
        const root = makeProjectRepo(dir);
        const registered = await fetch(`${runtime.httpUrl}/projects`, {
          body: JSON.stringify({ rootPath: root }),
          headers: { "content-type": "application/json", ...AUTH },
          method: "POST",
        });
        const { project } = (await registered.json()) as {
          project: ProjectWithWorkspacesDto;
        };
        const planId = `${project.id}:plan`;

        await mcpCall(runtime.httpUrl, planId, "create_mission", {
          goal: "Revive the wedged run",
          name: "Wedge Revival",
        });
        const approved = await postAction(
          runtime.httpUrl,
          planId,
          "approve-mission"
        );
        expect(approved.status).toBe(200);
        const missionId = (approved.body as { mission: WorkspaceRowDto })
          .mission.id;

        const gated = await mcpCall(
          runtime.httpUrl,
          missionId,
          "transition_mission",
          {
            specSummary: "One Work Slice.",
            tasks: [
              {
                description: "Create alpha.ts",
                key: "a",
                maxRetries: 3,
                title: "Alpha",
              },
            ],
            to: "build",
          }
        );
        expect(gated.isError).toBe(false);
        const buildApproved = await postAction(
          runtime.httpUrl,
          missionId,
          "approve-build",
          {
            mode: "dag",
          }
        );
        expect(buildApproved.status).toBe(200);

        const ws = new WebSocket(`${runtime.wsUrl}?token=test-token`);
        ws.addEventListener("message", (message) => {
          events.push(JSON.parse(String(message.data)) as ServerEvent);
        });
        await new Promise<void>((resolve) => {
          ws.addEventListener("open", () => resolve(), { once: true });
        });
        const orchestrationEvents = (): Extract<
          ServerEvent,
          { type: "mission.orchestration.updated" }
        >[] =>
          events.filter(
            (
              event
            ): event is Extract<
              ServerEvent,
              { type: "mission.orchestration.updated" }
            > =>
              event.type === "mission.orchestration.updated" &&
              event.workspaceId === missionId
          );
        const workerIds = (): Set<string> =>
          new Set(
            events
              .filter(
                (
                  event
                ): event is Extract<ServerEvent, { workspaceId: string }> =>
                  "workspaceId" in event &&
                  event.workspaceId !== undefined &&
                  event.workspaceId.includes(":w:")
              )
              .map((event) => event.workspaceId)
          );

        // Every worker turn ends without `complete_task`, so the circuit
        // breaker trips after three strikes: the task is left `failed` and no
        // further worker can ever be scheduled.
        await waitForCondition(
          () =>
            orchestrationEvents().some((event) =>
              event.snapshot.nodes.some(
                (node) => node.role === "worker" && node.status === "failed"
              )
            ),
          "circuit breaker wedges the run"
        );
        const wedgedWorkers = workerIds().size;

        // An explicit `workspace.resume` for the Mission revives the wedged run.
        ws.send(
          JSON.stringify({
            type: "workspace.resume",
            workspaceIds: [missionId],
          })
        );
        await waitForCondition(
          () => workerIds().size > wedgedWorkers,
          "revived worker spawn"
        );
        await waitForCondition(
          () =>
            orchestrationEvents().some((event) =>
              event.snapshot.nodes.some(
                (node) => node.role === "worker" && node.status === "active"
              )
            ),
          "reset task running again in the snapshot"
        );

        ws.close();
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    }
  );

  it(
    "queues a Leader wake that arrives mid-turn and delivers it after the turn ends",
    { timeout: 60_000 },
    async () => {
      const dir = makeTempDir("sakti-dag-wake-queue-");
      const scope = Effect.runSync(Scope.make());
      const runtime: RuntimeHandle = await Effect.runPromise(
        startRuntime({
          dbPath: path.join(dir, "history.sqlite3"),
          harnessScriptPath: HARNESS_SCRIPT_PATH,
          token: "test-token",
        }).pipe(Scope.provide(scope))
      );
      const events: ServerEvent[] = [];
      const waitForCondition = (
        condition: () => boolean,
        label: string,
        timeoutMs = 30_000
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
          }, 25);
        });
      try {
        const root = makeProjectRepo(dir);
        const registered = await fetch(`${runtime.httpUrl}/projects`, {
          body: JSON.stringify({ rootPath: root }),
          headers: { "content-type": "application/json", ...AUTH },
          method: "POST",
        });
        const { project } = (await registered.json()) as {
          project: ProjectWithWorkspacesDto;
        };
        const planId = `${project.id}:plan`;

        await mcpCall(runtime.httpUrl, planId, "create_mission", {
          goal: "Queue the Leader wake",
          name: "Wake Queue",
        });
        const approved = await postAction(
          runtime.httpUrl,
          planId,
          "approve-mission"
        );
        expect(approved.status).toBe(200);
        const missionId = (approved.body as { mission: WorkspaceRowDto })
          .mission.id;

        const gated = await mcpCall(
          runtime.httpUrl,
          missionId,
          "transition_mission",
          {
            specSummary: "One Work Slice.",
            tasks: [
              {
                description: "Create alpha.ts",
                key: "a",
                maxRetries: 1,
                title: "Alpha",
              },
            ],
            to: "build",
          }
        );
        expect(gated.isError).toBe(false);

        const ws = new WebSocket(`${runtime.wsUrl}?token=test-token`);
        ws.addEventListener("message", (message) => {
          events.push(JSON.parse(String(message.data)) as ServerEvent);
        });
        await new Promise<void>((resolve) => {
          ws.addEventListener("open", () => resolve(), { once: true });
        });

        const buildApproved = await postAction(
          runtime.httpUrl,
          missionId,
          "approve-build",
          {
            mode: "dag",
          }
        );
        expect(buildApproved.status).toBe(200);

        const missionTurnEnds = (): Extract<
          ServerEvent,
          { type: "turn.end" }
        >[] =>
          events.filter(
            (event): event is Extract<ServerEvent, { type: "turn.end" }> =>
              event.type === "turn.end" && event.workspaceId === missionId
          );
        const missionText = (): string =>
          events
            .filter(
              (event): event is Extract<ServerEvent, { type: "acp.update" }> =>
                event.type === "acp.update" &&
                event.workspaceId === missionId &&
                event.payload.kind === "text"
            )
            .map((event) =>
              "text" in event.payload && typeof event.payload.text === "string"
                ? event.payload.text
                : ""
            )
            .join("");
        const decisionBriefCount = (): number =>
          missionText().split("Orchestration decision considered").length - 1;
        const orchestrationEvents = (): Extract<
          ServerEvent,
          { type: "mission.orchestration.updated" }
        >[] =>
          events.filter(
            (
              event
            ): event is Extract<
              ServerEvent,
              { type: "mission.orchestration.updated" }
            > =>
              event.type === "mission.orchestration.updated" &&
              event.workspaceId === missionId
          );

        // Strike 1 trips the breaker (maxRetries 1) and the wake brief starts a
        // Leader turn that streams for a fixed 5s window.
        await waitForCondition(
          () =>
            orchestrationEvents().some((event) =>
              event.snapshot.nodes.some(
                (node) => node.role === "worker" && node.status === "failed"
              )
            ),
          "circuit breaker wedges the run"
        );
        await waitForCondition(
          () => decisionBriefCount() >= 1,
          "first wake brief turn starts"
        );

        // The resumed run spawns a fresh worker attempt inside that window;
        // its failure raises a second wake, which must queue behind the busy
        // Leader instead of being dropped.
        ws.send(
          JSON.stringify({
            type: "workspace.resume",
            workspaceIds: [missionId],
          })
        );
        await waitForCondition(
          () => missionTurnEnds().length >= 2 && decisionBriefCount() >= 2,
          "queued wake brief delivered after the busy turn ends"
        );

        ws.close();
      } finally {
        await Effect.runPromise(Scope.close(scope, Exit.void));
      }
    }
  );
});

/**
 * Drives one task to a merge conflict: `a` and `b` both rewrite the same line
 * of `shared.ts`, so whichever merges second conflicts and enters repair.
 */
const conflictSandbox = (
  prefix: string,
  startWorkerTurn?: DagSchedulerCallbacks["startWorkerTurn"]
): DagSandbox =>
  makeDagSandbox(
    prefix,
    SUCCESS_SETUP,
    startWorkerTurn === undefined ? {} : { startWorkerTurn }
  );

const writeSharedFile = (
  sandbox: DagSandbox,
  key: string,
  line: string
): void => {
  const worktreePath =
    attemptsFor(sandbox, taskByKey(sandbox, key).id).at(-1)?.worktreePath ?? "";
  fs.writeFileSync(path.join(worktreePath, "shared.ts"), `${line}\n`);
};

const startConflict = async (sandbox: DagSandbox): Promise<void> => {
  await run(
    sandbox.scheduler.startDagRun({
      missionId: sandbox.context.missionId,
      mode: "dag",
      tasks: [
        {
          description: "Write shared.ts",
          key: "a",
          ownedPaths: ["shared.ts"],
          title: "Alpha",
        },
        {
          description: "Rewrite shared.ts",
          key: "b",
          ownedPaths: ["shared.ts"],
          title: "Beta",
        },
      ],
    })
  );
  expect(attemptsFor(sandbox, taskByKey(sandbox, "a").id)).toHaveLength(1);
  expect(attemptsFor(sandbox, taskByKey(sandbox, "b").id)).toHaveLength(1);
  writeSharedFile(sandbox, "a", "export const shared = 'alpha';");
  await run(
    sandbox.scheduler.handleCompleteTask({
      summary: "alpha wrote shared.ts",
      workerWorkspaceId: workerWorkspaceIdOf(sandbox, "a"),
    })
  );
  writeSharedFile(sandbox, "b", "export const shared = 'beta';");
};

describe("DagScheduler conflict repair dispatch", () => {
  it("marks a repair attempt running once its turn is dispatched", async () => {
    const sandbox = conflictSandbox("sakti-dag-conflict-sent-");
    try {
      await startConflict(sandbox);
      sandbox.store.stampRuntimeEpoch("epoch-conflict");
      const result = await run(
        sandbox.scheduler.handleCompleteTask({
          summary: "beta rewrote shared.ts",
          workerWorkspaceId: workerWorkspaceIdOf(sandbox, "b"),
        })
      );

      expect(result.detail).toContain("repairing inside the worker worktree");
      const attempts = attemptsFor(sandbox, taskByKey(sandbox, "b").id);
      expect(attempts).toHaveLength(2);
      // The repair is a launch: a delivered turn marks it dispatched, so it no
      // longer reads as a worker that has not started for twelve minutes.
      expect(attempts.at(-1)?.status).toBe("running");
      // And it belongs to this boot, so recovery leaves it alone.
      expect(attempts.at(-1)?.runtimeEpoch).toBe("epoch-conflict");
      expect(sandbox.calls.started).toHaveLength(3);
    } finally {
      sandbox.dispose();
    }
  });

  it("leaves the repair starting while its prompt is queued", async () => {
    const sandbox = conflictSandbox(
      "sakti-dag-conflict-queued-",
      (_workerWorkspaceId, prompt) =>
        Effect.sync(() => {
          if (prompt.includes("Conflict repair")) {
            return "queued" as const;
          }
          return "sent" as const;
        })
    );
    try {
      await startConflict(sandbox);
      // The raw scheduler: a queued repair keeps the attempt `starting`, so the
      // settled facade would wait for a launch that is intentionally pending.
      await run(
        sandbox.preparing.handleCompleteTask({
          summary: "beta rewrote shared.ts",
          workerWorkspaceId: workerWorkspaceIdOf(sandbox, "b"),
        })
      );

      // A queued prompt has not reached a turn, so the attempt must keep
      // reading as `starting` until the queue delivers it.
      expect(
        attemptsFor(sandbox, taskByKey(sandbox, "b").id).at(-1)?.status
      ).toBe("starting");
    } finally {
      sandbox.dispose();
    }
  });

  it("settles the repair attempt when its turn cannot start", async () => {
    let failRepair = false;
    const sandbox = conflictSandbox("sakti-dag-conflict-throw-", () =>
      failRepair
        ? Effect.die(new Error("harness refused the repair"))
        : Effect.succeed("sent" as const)
    );
    try {
      await startConflict(sandbox);
      failRepair = true;
      const result = await run(
        sandbox.scheduler.handleCompleteTask({
          summary: "beta rewrote shared.ts",
          workerWorkspaceId: workerWorkspaceIdOf(sandbox, "b"),
        })
      );

      expect(result.detail).toContain("repair turn could not start");
      const repair = attemptsFor(sandbox, taskByKey(sandbox, "b").id).at(-1);
      // Left `starting` it would be reaped minutes later; the failure has to
      // land now, with the reason (this task is at its retry ceiling, so the
      // settlement trips the breaker instead of returning to `ready`).
      expect(["failed", "circuit_broken"]).toContain(repair?.status);
      expect(repair?.lastError).toContain("harness refused the repair");
    } finally {
      sandbox.dispose();
    }
  });
});

/** Rewrites one attempt.s boot epoch, the way a previous process left it. */
const setAttemptEpoch = (
  sandbox: DagSandbox,
  attemptId: string,
  epoch: string
): void => {
  sandbox.opened.sqlite
    .prepare("UPDATE orchestration_attempts SET runtime_epoch = ? WHERE id = ?")
    .run(epoch, attemptId);
};

/** The newest attempt of one task in the sandbox run. */
const newestAttempt = (
  sandbox: DagSandbox,
  key: string
): OrchestrationAttemptRow => {
  const attempt = attemptsFor(sandbox, taskByKey(sandbox, key).id).at(-1);
  if (attempt === undefined) {
    throw new Error(`task ${key} has no attempt`);
  }
  return attempt;
};

describe("DagScheduler recovery honesty", () => {
  it("holds a launch until recovery opens the gate", async () => {
    const gate = createCompletionGate();
    const sandbox = makeDagSandbox("sakti-dag-recovery-gate-", SUCCESS_SETUP, {
      recoveryGate: gate,
    });
    try {
      const started = run(
        sandbox.preparing.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      // A launch that landed inside recovery could be settled by it; the run
      // must not exist until the gate opens.
      await run(Effect.sleep("60 millis"));
      expect(sandbox.snapshot()).toBeNull();
      gate.open();
      await started;
      await sandbox.waitIdle();
      expect(attemptsFor(sandbox, taskByKey(sandbox, "a").id)).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("leaves an attempt this process started alone", async () => {
    const sandbox = makeDagSandbox("sakti-dag-recovery-same-epoch-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const attempt = newestAttempt(sandbox, "a");
      setAttemptEpoch(sandbox, attempt.id, "epoch-current");

      await run(sandbox.scheduler.recoverActiveRunsOnStartup("epoch-current"));

      // Its harness cannot have been orphaned by a restart: this process is the
      // one that started it, so recovery reports the ambiguity instead of
      // killing live work.
      expect(newestAttempt(sandbox, "a").status).toBe("running");
      expect(newestAttempt(sandbox, "a").liveness).toBe("unverifiable");
      expect(taskByKey(sandbox, "a").status).toBe("running");
    } finally {
      sandbox.dispose();
    }
  });

  it("keeps pending wakes undelivered while a run is interrupted", async () => {
    const sandbox = makeDagSandbox("sakti-dag-recovery-pending-wake-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const runId = sandbox.snapshot()?.run.id ?? "";
      sandbox.store.recordPendingWake({
        body: "restart intervention brief",
        generation: 1,
        runId,
        taskId: taskByKey(sandbox, "a").id,
      });

      await run(sandbox.scheduler.recoverActiveRunsOnStartup("epoch-new"));

      expect(sandbox.snapshot()?.run.status).toBe("interrupted");
      expect(sandbox.store.listPendingWakes(runId)).toHaveLength(1);
      expect(sandbox.store.listPendingWakes(runId)[0]?.deliveryState).toBe(
        "pending"
      );
      expect(sandbox.calls.wakeLeader).toHaveLength(0);
      expect(sandbox.calls.started).toHaveLength(1);

      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));

      expect(sandbox.store.listPendingWakes(runId)).toHaveLength(0);
      expect(sandbox.calls.wakeLeader).toHaveLength(1);
      expect(sandbox.calls.wakeLeader[0]?.prompt).toContain(
        "restart intervention brief"
      );
    } finally {
      sandbox.dispose();
    }
  });

  it("resumes a running attempt in place and deduplicates repeated Resume All", async () => {
    const sandbox = makeDagSandbox("sakti-dag-resume-in-place-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              ownedPaths: ["src/alpha.ts"],
              title: "Alpha",
            },
          ],
        })
      );
      const before = newestAttempt(sandbox, "a");
      await run(sandbox.scheduler.recoverActiveRunsOnStartup("epoch-resume"));
      expect(sandbox.snapshot()?.run.status).toBe("interrupted");
      const interruptedProjection = buildDbOrchestrationSnapshot(
        sandbox.snapshot() as OrchestrationRunSnapshot,
        missionSnapshotInput(sandbox, "build")
      );
      expect(
        interruptedProjection.nodes.find((node) => node.id === before.taskId)
          ?.status
      ).toBe("interrupted");
      expect(
        interruptedProjection.nodes.find((node) => node.id === before.taskId)
          ?.subtitle
      ).toContain("interrupted");

      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));
      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));

      const after = newestAttempt(sandbox, "a");
      expect(attemptsFor(sandbox, before.taskId)).toHaveLength(1);
      expect(after.id).toBe(before.id);
      expect(after.workerWorkspaceId).toBe(before.workerWorkspaceId);
      expect(after.worktreePath).toBe(before.worktreePath);
      expect(after.branch).toBe(before.branch);
      expect(after.status).toBe("running");
      expect(after.revivalCount).toBe(1);
      expect(after.lastRevivedAt).not.toBeNull();
      expect(after.runtimeEpoch).toBe("epoch-resume");
      expect(sandbox.snapshot()?.run.status).toBe("running");
      expect(sandbox.calls.started).toHaveLength(2);
      expect(sandbox.calls.setups).toHaveLength(1);
      expect(sandbox.calls.started[1]?.workerWorkspaceId).toBe(
        before.workerWorkspaceId
      );
      expect(sandbox.calls.started[1]?.prompt).toContain("Continue task `a`");
      expect(sandbox.calls.started[1]?.prompt).toContain("src/alpha.ts");
      expect(sandbox.calls.started[1]?.prompt).toContain(
        "may have completed or may still be running"
      );
    } finally {
      sandbox.dispose();
    }
  });

  it("re-briefs the outstanding question when resuming a parked attempt in place", async () => {
    const sandbox = makeDagSandbox("sakti-dag-resume-parked-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      await run(
        sandbox.scheduler.handleMessageLeader({
          kind: "question",
          message: "Should alpha export a factory?",
          workerWorkspaceId: workerWorkspaceIdOf(sandbox, "a"),
        })
      );
      const before = newestAttempt(sandbox, "a");
      await run(sandbox.scheduler.recoverActiveRunsOnStartup("epoch-parked"));

      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));

      const after = newestAttempt(sandbox, "a");
      expect(after.id).toBe(before.id);
      expect(after.workerWorkspaceId).toBe(before.workerWorkspaceId);
      expect(after.worktreePath).toBe(before.worktreePath);
      expect(after.status).toBe("parked");
      expect(taskByKey(sandbox, "a").status).toBe("parked");
      expect(after.revivalCount).toBe(1);
      expect(attemptsFor(sandbox, before.taskId)).toHaveLength(1);
      expect(sandbox.calls.started).toHaveLength(1);
      expect(sandbox.calls.wakeLeader).toHaveLength(2);
      expect(sandbox.calls.wakeLeader.at(-1)?.prompt).toContain(
        "Should alpha export a factory?"
      );
    } finally {
      sandbox.dispose();
    }
  });

  it("revives interrupted attempts only within the run concurrency bound", async () => {
    const sandbox = makeDagSandbox("sakti-dag-resume-capacity-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          maxConcurrent: 2,
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            { description: "Create alpha.ts", key: "a", title: "Alpha" },
            { description: "Create beta.ts", key: "b", title: "Beta" },
          ],
        })
      );
      expect(sandbox.calls.started).toHaveLength(2);
      await run(sandbox.scheduler.recoverActiveRunsOnStartup("epoch-capacity"));
      sandbox.opened.sqlite
        .prepare(
          "UPDATE orchestration_runs SET max_concurrent = 1 WHERE mission_workspace_id = ?"
        )
        .run(sandbox.context.missionId);

      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));

      expect(sandbox.calls.started).toHaveLength(3);
      expect(
        sandbox.store.listInterruptedAttempts(sandbox.snapshot()?.run.id ?? "")
      ).toHaveLength(1);
      expect(
        sandbox.store.countRunningAttempts(sandbox.snapshot()?.run.id ?? "")
      ).toBe(1);
      expect(sandbox.snapshot()?.run.status).toBe("running");

      const runningTask = (sandbox.snapshot()?.tasks ?? []).find(
        (task) => task.status === "running"
      );
      expect(runningTask).toBeDefined();
      await writeAndComplete(sandbox, {
        fileName: `${runningTask?.key ?? "worker"}.ts`,
        key: runningTask?.key ?? "",
        summary: "first revived slice complete",
      });
      expect(
        sandbox.store.listInterruptedAttempts(sandbox.snapshot()?.run.id ?? "")
      ).toHaveLength(0);
      expect(sandbox.calls.started).toHaveLength(4);
    } finally {
      sandbox.dispose();
    }
  });

  it("falls back to a fresh attempt when the preserved worktree is missing", async () => {
    const sandbox = makeDagSandbox("sakti-dag-resume-missing-worktree-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const before = newestAttempt(sandbox, "a");
      await run(sandbox.scheduler.recoverActiveRunsOnStartup("epoch-missing"));
      fs.rmSync(before.worktreePath, { force: true, recursive: true });
      git(sandbox.context.projectRoot, ["worktree", "prune"]);

      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));

      const attempts = attemptsFor(sandbox, before.taskId);
      expect(attempts).toHaveLength(2);
      expect(attempts[0]?.status).toBe("cancelled");
      expect(attempts[1]?.worktreePath).not.toBe(before.worktreePath);
      expect(attempts[1]?.status).toBe("running");
      expect(sandbox.calls.started).toHaveLength(2);
    } finally {
      sandbox.dispose();
    }
  });

  it("falls back to a fresh session and attempt in the preserved worktree", async () => {
    const workerWorkspaceIds: string[] = [];
    let starts = 0;
    const sandbox = makeDagSandbox(
      "sakti-dag-resume-session-fallback-",
      SUCCESS_SETUP,
      {
        startWorkerTurn: (workerWorkspaceId) =>
          Effect.sync(() => {
            workerWorkspaceIds.push(workerWorkspaceId);
            starts += 1;
            if (starts === 2) {
              throw new Error("saved session expired");
            }
            return "sent" as const;
          }),
      }
    );
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const before = newestAttempt(sandbox, "a");
      await run(sandbox.scheduler.recoverActiveRunsOnStartup("epoch-session"));

      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));

      const attempts = attemptsFor(sandbox, before.taskId);
      expect(attempts).toHaveLength(2);
      expect(attempts[0]?.status).toBe("cancelled");
      expect(attempts[1]?.status).toBe("running");
      expect(attempts[1]?.worktreePath).toBe(before.worktreePath);
      expect(attempts[1]?.branch).toBe(before.branch);
      expect(attempts[1]?.workerWorkspaceId).not.toBe(before.workerWorkspaceId);
      expect(workerWorkspaceIds).toHaveLength(3);
      expect(sandbox.calls.setups).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });

  it("keeps a queued revival starting until its turn is dispatched", async () => {
    const prompts: string[] = [];
    let starts = 0;
    const sandbox = makeDagSandbox("sakti-dag-resume-queued-", SUCCESS_SETUP, {
      startWorkerTurn: (_workerWorkspaceId, prompt) =>
        Effect.sync(() => {
          prompts.push(prompt);
          starts += 1;
          return starts === 1 ? ("sent" as const) : ("queued" as const);
        }),
    });
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const before = newestAttempt(sandbox, "a");
      await run(sandbox.scheduler.recoverActiveRunsOnStartup("epoch-queued"));

      await run(sandbox.preparing.resumeRun(sandbox.context.missionId));

      expect(newestAttempt(sandbox, "a").status).toBe("starting");
      expect(newestAttempt(sandbox, "a").id).toBe(before.id);
      expect(prompts).toHaveLength(2);
      sandbox.scheduler.markWorkerDispatched(before.workerWorkspaceId);
      expect(newestAttempt(sandbox, "a").status).toBe("running");
    } finally {
      sandbox.dispose();
    }
  });

  it("stops a revival chain at the bounded retry limit", async () => {
    const sandbox = makeDagSandbox("sakti-dag-resume-loop-guard-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const attempt = newestAttempt(sandbox, "a");
      await run(sandbox.scheduler.recoverActiveRunsOnStartup("epoch-loop"));
      sandbox.opened.sqlite
        .prepare(
          "UPDATE orchestration_attempts SET revival_count = 3 WHERE id = ?"
        )
        .run(attempt.id);

      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));

      expect(sandbox.calls.started).toHaveLength(1);
      expect(newestAttempt(sandbox, "a").status).toBe("interrupted");
      expect(sandbox.snapshot()?.run.status).toBe("interrupted");
    } finally {
      sandbox.dispose();
    }
  });

  it("parks a restart-parked attempt as interrupted without a breaker scar", async () => {
    const sandbox = makeDagSandbox("sakti-dag-recovery-parked-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 1,
              title: "Alpha",
            },
          ],
        })
      );
      await run(
        sandbox.scheduler.handleMessageLeader({
          kind: "question",
          message: "which API shape?",
          workerWorkspaceId: workerWorkspaceIdOf(sandbox, "a"),
        })
      );
      expect(taskByKey(sandbox, "a").status).toBe("parked");

      await run(
        sandbox.scheduler.recoverActiveRunsOnStartup("epoch-after-restart")
      );

      // Awaiting a reply is not a failure: the attempt and task stay parked,
      // and the run is parked until the human explicitly resumes it.
      expect(newestAttempt(sandbox, "a").status).toBe("interrupted");
      expect(newestAttempt(sandbox, "a").lastError).toContain(
        "awaited a reply"
      );
      expect(taskByKey(sandbox, "a").status).toBe("parked");
      expect(taskByKey(sandbox, "a").failureCount).toBe(0);
      expect(sandbox.snapshot()?.run.status).toBe("interrupted");
    } finally {
      sandbox.dispose();
    }
  });

  it("completes an interrupted integration whose branch already merged", async () => {
    const sandbox = makeDagSandbox("sakti-dag-recovery-merged-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      // Land the merge the way `integrateWorkerAttempt` does — commit the worker
      // tree, then merge its branch — and leave the rows untouched: the crash
      // window is "git has the work, the attempt never learned of it".
      const attempt = newestAttempt(sandbox, "a");
      fs.writeFileSync(
        path.join(attempt.worktreePath, "alpha.ts"),
        "export const a = 1;\n"
      );
      git(attempt.worktreePath, ["add", "alpha.ts"]);
      git(attempt.worktreePath, ["commit", "-q", "-m", "alpha"]);
      git(sandbox.context.missionWorktreePath, [
        "merge",
        "--no-ff",
        "-m",
        "merge alpha",
        attempt.branch,
      ]);
      sandbox.opened.sqlite
        .prepare(
          `UPDATE orchestration_attempts
              SET integration_started_at = ?, runtime_epoch = 'epoch-old'
            WHERE id = ?`
        )
        .run(new Date().toISOString(), attempt.id);

      await run(sandbox.scheduler.recoverActiveRunsOnStartup("epoch-new"));

      // Git is the source of truth: re-running the slice would duplicate work
      // that is already on the Mission branch.
      expect(newestAttempt(sandbox, "a").status).toBe("completed");
      expect(taskByKey(sandbox, "a").status).toBe("completed");
      expect(
        progressBodies(sandbox).some((body) =>
          body.includes("integration recovered")
        )
      ).toBe(true);
    } finally {
      sandbox.dispose();
    }
  });

  it("marks an unmerged interrupted integration as interrupted for human resume", async () => {
    const sandbox = makeDagSandbox("sakti-dag-recovery-unmerged-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 2,
              title: "Alpha",
            },
          ],
        })
      );
      const attempt = newestAttempt(sandbox, "a");
      sandbox.opened.sqlite
        .prepare(
          `UPDATE orchestration_attempts
              SET integration_started_at = ?, runtime_epoch = 'epoch-old'
            WHERE id = ?`
        )
        .run(new Date().toISOString(), attempt.id);

      await run(sandbox.scheduler.recoverActiveRunsOnStartup("epoch-new"));

      const settled = newestAttempt(sandbox, "a");
      expect(settled.status).toBe("interrupted");
      expect(settled.lastError).toBe("interrupted mid-integration");
      expect(taskByKey(sandbox, "a").status).toBe("running");
      expect(sandbox.snapshot()?.run.status).toBe("interrupted");
    } finally {
      sandbox.dispose();
    }
  });
});

describe("DagScheduler launch preparation heartbeats", () => {
  it("heartbeats the starting attempt while its slow steps run", async () => {
    // A slow install: the preparation fiber must advertise life during it, or
    // the reaper reads a legitimately busy setup as a dead worker.
    const sandbox = makeDagSandbox(
      "sakti-dag-prepare-heartbeat-",
      SUCCESS_SETUP,
      {
        setupWorktree: (worktreePath) =>
          Effect.promise(async () => {
            await new Promise((resolve) => {
              setTimeout(resolve, 200);
            });
            expect(worktreePath.length).toBeGreaterThan(0);
            return SUCCESS_SETUP;
          }),
      }
    );
    try {
      await run(
        sandbox.preparing.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      await run(Effect.sleep("80 millis"));
      const attempt = attemptsFor(sandbox, taskByKey(sandbox, "a").id).at(-1);
      expect(attempt?.status).toBe("starting");
      expect(attempt?.heartbeatAt).not.toBeNull();
      await sandbox.waitIdle();
    } finally {
      sandbox.dispose();
    }
  });

  it("never reaps a preparing attempt whose steps are still inside the budget", async () => {
    const sandbox = makeDagSandbox("sakti-dag-prepare-budget-");
    try {
      await run(
        sandbox.preparing.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      await sandbox.waitIdle();
      const attempt = newestAttempt(sandbox, "a");
      // Aged start, but the preparation wrote a heartbeat: the deadline is
      // measured from the last activity, not from when the row was inserted.
      sandbox.opened.sqlite
        .prepare(
          "UPDATE orchestration_attempts SET started_at = ? WHERE id = ?"
        )
        .run(
          new Date(
            Date.now() - STARTING_ATTEMPT_DEADLINE_MS - 60_000
          ).toISOString(),
          attempt.id
        );
      sandbox.opened.sqlite
        .prepare(
          "UPDATE orchestration_attempts SET status = 'starting', heartbeat_at = ?, updated_at = ? WHERE id = ?"
        )
        .run(new Date().toISOString(), new Date().toISOString(), attempt.id);

      expect(reapStaleAttempts(sandbox.store).reaped).toEqual([]);
    } finally {
      sandbox.dispose();
    }
  });
});

describe("DagScheduler user-cancelled worker turns", () => {
  it("settles the attempt cancelled, spares the failures and reschedules", async () => {
    const sandbox = makeDagSandbox("sakti-dag-user-cancel-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 2,
              title: "Alpha",
            },
          ],
        })
      );
      const attempt = newestAttempt(sandbox, "a");
      expect(sandbox.calls.started).toHaveLength(1);

      await run(
        sandbox.scheduler.handleUserCancelledWorkerTurn(
          attempt.workerWorkspaceId
        )
      );

      // A human pressing Cancel is a decision, not a worker defect.
      expect(attemptsFor(sandbox, taskByKey(sandbox, "a").id)[0]?.status).toBe(
        "cancelled"
      );
      expect(
        attemptsFor(sandbox, taskByKey(sandbox, "a").id)[0]?.lastError
      ).toBe("cancelled by user");
      expect(taskByKey(sandbox, "a").failureCount).toBe(0);
      expect(taskByKey(sandbox, "a").status).toBe("running");
      // The freed slot is reused by a fresh worker without the Leader asking.
      expect(attemptsFor(sandbox, taskByKey(sandbox, "a").id)).toHaveLength(2);
      expect(sandbox.calls.started).toHaveLength(2);
      expect(sandbox.calls.released).toContain(attempt.workerWorkspaceId);
    } finally {
      sandbox.dispose();
    }
  });

  it("is a no-op once the attempt already settled", async () => {
    const sandbox = makeDagSandbox("sakti-dag-user-cancel-settled-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      await writeAndComplete(sandbox, {
        fileName: "alpha.ts",
        key: "a",
        summary: "Alpha done",
      });
      const attempt = newestAttempt(sandbox, "a");

      await run(
        sandbox.scheduler.handleUserCancelledWorkerTurn(
          attempt.workerWorkspaceId
        )
      );

      expect(taskByKey(sandbox, "a").status).toBe("completed");
      expect(sandbox.calls.started).toHaveLength(1);
    } finally {
      sandbox.dispose();
    }
  });
});

describe("DagScheduler parked revival and scheduling hygiene", () => {
  it("keeps a queued reply parked until its turn is created", async () => {
    const delivered: { prompt: string; workerWorkspaceId: string }[] = [];
    let queueNext = false;
    const sandbox = makeDagSandbox("sakti-dag-revival-queued-", SUCCESS_SETUP, {
      startWorkerTurn: (workerWorkspaceId, prompt) =>
        Effect.sync(() => {
          delivered.push({ prompt, workerWorkspaceId });
          return queueNext ? ("queued" as const) : ("sent" as const);
        }),
    });
    try {
      await run(
        sandbox.scheduler.startDagRun({
          maxConcurrent: 1,
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const taskId = taskByKey(sandbox, "a").id;
      const workerWorkspaceId =
        attemptsFor(sandbox, taskId)[0]?.workerWorkspaceId ?? "";
      await run(
        sandbox.scheduler.handleMessageLeader({
          kind: "question",
          message: "Factory or constant?",
          workerWorkspaceId,
        })
      );
      expect(attemptsFor(sandbox, taskId)[0]?.status).toBe("parked");

      queueNext = true;
      const resumed = await run(
        sandbox.scheduler.handleMessageWorker({
          message: "Use a factory.",
          missionId: sandbox.context.missionId,
          mode: "reply",
          taskId: "a",
        })
      );
      // The prompt went out, but the worker's live turn still owns the
      // workspace: nothing may claim the reply resumed anything yet.
      expect(resumed.detail).toContain("queued");
      expect(resumed.taskStatus).toBe("parked");
      expect(attemptsFor(sandbox, taskId)[0]?.status).toBe("parked");
      expect(taskByKey(sandbox, "a").status).toBe("parked");
      expect(delivered).toHaveLength(2);
      expect(delivered[1]?.workerWorkspaceId).toBe(workerWorkspaceId);
      expect(delivered[1]?.prompt).toContain("Use a factory.");

      // The hub marks the attempt when the drained prompt's turn is created;
      // that mark is what resumes attempt and task together.
      expect(sandbox.preparing.markWorkerDispatched(workerWorkspaceId)).toBe(
        true
      );
      expect(attemptsFor(sandbox, taskId)[0]?.status).toBe("running");
      expect(taskByKey(sandbox, "a").status).toBe("running");
    } finally {
      sandbox.dispose();
    }
  });

  it("reads the newest attempt by insertion order when legacy renumbering scrambled attempt_number", async () => {
    const sandbox = makeDagSandbox("sakti-dag-legacy-order-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [{ description: "Create alpha.ts", key: "a", title: "Alpha" }],
        })
      );
      const taskId = taskByKey(sandbox, "a").id;
      const firstAttempt = attemptsFor(sandbox, taskId)[0];
      if (firstAttempt === undefined) {
        throw new Error("the launch never recorded an attempt");
      }
      // Settle the first attempt so a second live attempt is legal, then
      // rebuild the migration-19 scar: the older row carries the larger
      // attempt_number.
      sandbox.store.settleAttemptCancelled({
        attemptId: firstAttempt.id,
        lastError: "test fixture",
      });
      const now = new Date().toISOString();
      const secondWorker = "proj:dag-legacy-worker-2";
      sandbox.opened.sqlite
        .prepare(
          `INSERT INTO workspaces
             (id, project_id, kind, name, branch, base_branch, worktree_path, status, phase,
              workflow, goal, harness_id, overrides_profile, verify_round, created_at, updated_at)
           VALUES (?, 'proj', 'worker', 'Alpha 2', 'worker/alpha-2', 'main', '/tmp/alpha-2', 'in_progress',
                   'build', 'full', 'Ship the DAG', 'vibe-acp', 0, 0, ?, ?)`
        )
        .run(secondWorker, now, now);
      sandbox.opened.sqlite
        .prepare(
          `UPDATE orchestration_attempts SET attempt_number = 1001 WHERE id = ?`
        )
        .run(firstAttempt.id);
      sandbox.opened.sqlite
        .prepare(
          `INSERT INTO orchestration_attempts
             (id, task_id, attempt_number, worker_workspace_id, branch, worktree_path, status)
           VALUES (?, ?, 2, ?, 'worker/alpha-2', '/tmp/alpha-2', 'parked')`
        )
        .run("attempt-legacy-order-2", taskId, secondWorker);
      sandbox.opened.sqlite
        .prepare(
          `UPDATE orchestration_tasks SET status = 'parked' WHERE id = ?`
        )
        .run(taskId);

      const resumed = await run(
        sandbox.scheduler.handleMessageWorker({
          message: "Continue with the second worker.",
          missionId: sandbox.context.missionId,
          mode: "reply",
          taskId: "a",
        })
      );
      // The reply reaches the newest-inserted attempt's worker, not the row
      // with the largest attempt_number (the cancelled first attempt).
      expect(sandbox.calls.started).toHaveLength(2);
      expect(sandbox.calls.started.at(-1)?.workerWorkspaceId).toBe(
        secondWorker
      );
      expect(resumed.taskStatus).toBe("running");
    } finally {
      sandbox.dispose();
    }
  });

  it("deletes a refused claim's workspace row instead of archiving it", async () => {
    const sandbox = makeDagSandbox("sakti-dag-refused-claim-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          maxConcurrent: 2,
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            { description: "Create alpha.ts", key: "a", title: "Alpha" },
            { description: "Create beta.ts", key: "b", title: "Beta" },
          ],
        })
      );
      const betaTask = taskByKey(sandbox, "b");
      const betaAttempt = attemptsFor(sandbox, betaTask.id).at(-1);
      if (betaAttempt === undefined) {
        throw new Error("beta never launched");
      }
      // Recovery-crash shape: a `ready` task still holding a live attempt row.
      sandbox.store.settleAttemptCancelled({
        attemptId: betaAttempt.id,
        lastError: "test fixture",
      });
      const now = new Date().toISOString();
      const phantomWorker = "proj:dag-phantom-worker";
      sandbox.opened.sqlite
        .prepare(
          `INSERT INTO workspaces
             (id, project_id, kind, name, branch, base_branch, worktree_path, status, phase,
              workflow, goal, harness_id, overrides_profile, verify_round, created_at, updated_at)
           VALUES (?, 'proj', 'worker', 'Beta phantom', 'worker/beta-2', 'main', '/tmp/beta-2', 'in_progress',
                   'build', 'full', 'Ship the DAG', 'vibe-acp', 0, 0, ?, ?)`
        )
        .run(phantomWorker, now, now);
      sandbox.opened.sqlite
        .prepare(
          `INSERT INTO orchestration_attempts
             (id, task_id, attempt_number, worker_workspace_id, branch, worktree_path, status)
           VALUES (?, ?, 2, ?, 'worker/beta-2', '/tmp/beta-2', 'parked')`
        )
        .run("attempt-refused-claim", betaTask.id, phantomWorker);

      const started = await run(
        sandbox.scheduler.scheduleReadyTasks(sandbox.snapshot()?.run.id ?? "")
      );

      // The pass refuses beta (its live parked attempt) and the claim's
      // workspace row is gone — not archived, not left as a ghost.
      expect(started).toStrictEqual([]);
      const workerRows = sandbox.opened.sqlite
        .prepare(`SELECT status FROM workspaces WHERE kind = 'worker'`)
        .all() as { status: string }[];
      expect(workerRows).toHaveLength(3);
      expect(workerRows.every((row) => row.status !== "archived")).toBe(true);
    } finally {
      sandbox.dispose();
    }
  });

  it("skips a capacity-refused task without ending the pass", async () => {
    let runId = "";
    let hiddenTaskId = "";
    let phantomArmed = false;
    const sandbox = makeDagSandbox("sakti-dag-capacity-skip-", SUCCESS_SETUP, {
      missionContext: (missionWorkspaceId) =>
        Effect.sync(() => {
          if (missionWorkspaceId !== sandbox.context.missionId) {
            return null;
          }
          if (phantomArmed) {
            // A second scheduler claims the last slot inside the window
            // between this pass's capacity read and the claim's transaction.
            // `d` is ready in the table but hidden behind its unmet edge, so
            // only the store's claim (which does not check edges) can take it.
            phantomArmed = false;
            const now = new Date().toISOString();
            const phantomWorker = "proj:dag-capacity-phantom";
            sandbox.opened.sqlite
              .prepare(
                `INSERT INTO workspaces
                   (id, project_id, kind, name, branch, base_branch, worktree_path, status, phase,
                    workflow, goal, harness_id, overrides_profile, verify_round, created_at, updated_at)
                 VALUES (?, 'proj', 'worker', 'Delta phantom', 'worker/delta-1', 'main', '/tmp/delta-1', 'in_progress',
                         'build', 'full', 'Ship the DAG', 'vibe-acp', 0, 0, ?, ?)`
              )
              .run(phantomWorker, now, now);
            const phantom = sandbox.store.claimTaskForLaunch({
              branch: "worker/delta-1",
              runId,
              taskId: hiddenTaskId,
              workerWorkspaceId: phantomWorker,
              worktreePath: "/tmp/delta-1",
            });
            if ("refused" in phantom) {
              throw new Error(
                `the phantom claim was refused: ${String(phantom.refused)}`
              );
            }
          }
          return sandbox.context;
        }),
    });
    try {
      await run(
        sandbox.scheduler.startDagRun({
          maxConcurrent: 3,
          missionId: sandbox.context.missionId,
          mode: "dag",
          edges: [{ fromKey: "a", kind: "depends_on", toKey: "d" }],
          tasks: [
            { description: "Create alpha.ts", key: "a", title: "Alpha" },
            { description: "Create beta.ts", key: "b", title: "Beta" },
            { description: "Create gamma.ts", key: "c", title: "Gamma" },
            { description: "Create delta.ts", key: "d", title: "Delta" },
          ],
        })
      );
      const runRow = sandbox.snapshot()?.run;
      if (runRow === undefined) {
        throw new Error("the run never started");
      }
      runId = runRow.id;
      hiddenTaskId = taskByKey(sandbox, "d").id;
      // A retry marked the edge-blocked task ready: visible to the store's
      // claim, still hidden from `listReadyTasks` by its unmet edge.
      sandbox.opened.sqlite
        .prepare(`UPDATE orchestration_tasks SET status = 'ready' WHERE id = ?`)
        .run(hiddenTaskId);
      // Free the slot beta holds and re-arm its task: the pass then has one
      // candidate (beta) and one free slot for the hook to steal.
      const betaAttempt = attemptsFor(sandbox, taskByKey(sandbox, "b").id).at(
        -1
      );
      if (betaAttempt === undefined) {
        throw new Error("beta never launched");
      }
      sandbox.store.settleAttemptCancelled({
        attemptId: betaAttempt.id,
        lastError: "test fixture",
      });

      phantomArmed = true;
      const started = await run(sandbox.scheduler.scheduleReadyTasks(runId));

      // The capacity refusal skipped beta, the pass still ended cleanly, and
      // the refused claim left no workspace row behind.
      expect(started).toStrictEqual([]);
      expect(attemptsFor(sandbox, taskByKey(sandbox, "b").id)).toHaveLength(1);
      const workerRows = sandbox.opened.sqlite
        .prepare(`SELECT status FROM workspaces WHERE kind = 'worker'`)
        .all() as { status: string }[];
      expect(workerRows).toHaveLength(4);
      expect(workerRows.every((row) => row.status !== "archived")).toBe(true);
    } finally {
      sandbox.dispose();
    }
  });

  it("serializes the run's spec commit behind the mission worktree lock", async () => {
    const sandbox = makeDagSandbox("sakti-dag-spec-lock-");
    try {
      await run(
        Effect.gen(function* () {
          const lock = missionWorktreeLock(sandbox.context.missionId);
          const holder = yield* Effect.forkChild(lock.withPermit(Effect.never));
          yield* Effect.sleep("20 millis");
          const start = yield* Effect.forkChild(
            sandbox.preparing.startDagRun({
              maxConcurrent: 1,
              missionId: sandbox.context.missionId,
              mode: "dag",
              tasks: [
                { description: "Create alpha.ts", key: "a", title: "Alpha" },
              ],
            })
          );
          yield* Effect.sleep("100 millis");
          // Blocked at the spec commit: the run does not exist yet.
          const runsWhileHeld = sandbox.opened.sqlite
            .prepare(`SELECT count(*) AS count FROM orchestration_runs`)
            .get() as { count: number };
          expect(Number(runsWhileHeld.count)).toBe(0);
          yield* Fiber.interrupt(holder);
          const created = yield* Fiber.join(start);
          expect(created.maxConcurrent).toBe(1);
        })
      );
    } finally {
      sandbox.dispose();
    }
  });
});

describe("DagScheduler run status repair", () => {
  it("ends a run failed when its only task exhausts its retries", async () => {
    const sandbox = makeDagSandbox("sakti-dag-run-failed-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 1,
              title: "Alpha",
            },
          ],
        })
      );

      await run(
        sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
          workerWorkspaceIdOf(sandbox, "a")
        )
      );

      expect(taskByKey(sandbox, "a").status).toBe("failed");
      expect(sandbox.snapshot()?.run.status).toBe("failed");
      // The verdict is durable run history, not only a console line.
      const verdicts = (sandbox.snapshot()?.messages ?? []).filter((message) =>
        message.body.startsWith("run failed")
      );
      expect(verdicts).toHaveLength(1);
      expect(verdicts[0]?.body).toContain("`a`");
      expect(verdicts[0]?.body).toContain("Resume All");
    } finally {
      sandbox.dispose();
    }
  });

  it("keeps a run schedulable while a failed task has a running sibling", async () => {
    const sandbox = makeDagSandbox("sakti-dag-run-mixed-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          maxConcurrent: 2,
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 1,
              title: "Alpha",
            },
            { description: "Create beta.ts", key: "b", title: "Beta" },
          ],
        })
      );
      expect(sandbox.calls.started).toHaveLength(2);

      await run(
        sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
          workerWorkspaceIdOf(sandbox, "a")
        )
      );

      expect(taskByKey(sandbox, "a").status).toBe("failed");
      expect(taskByKey(sandbox, "b").status).toBe("running");
      expect(sandbox.snapshot()?.run.status).toBe("running");
      expect(
        (sandbox.snapshot()?.messages ?? []).filter((message) =>
          message.body.startsWith("run failed")
        )
      ).toHaveLength(0);
    } finally {
      sandbox.dispose();
    }
  });

  it("revives a failed run on resume and relaunches the failed task", async () => {
    const sandbox = makeDagSandbox("sakti-dag-run-revive-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 1,
              title: "Alpha",
            },
          ],
        })
      );
      await run(
        sandbox.scheduler.handleWorkerTurnEndedWithoutCompletion(
          workerWorkspaceIdOf(sandbox, "a")
        )
      );
      expect(sandbox.snapshot()?.run.status).toBe("failed");

      await run(sandbox.scheduler.resumeRun(sandbox.context.missionId));

      // The run is driven again and the reset task launched with a fresh worker.
      expect(sandbox.snapshot()?.run.status).toBe("running");
      expect(taskByKey(sandbox, "a").status).toBe("running");
      expect(sandbox.calls.started).toHaveLength(2);
    } finally {
      sandbox.dispose();
    }
  });

  it("parks the run interrupted when startup recovery preserves its only task", async () => {
    const sandbox = makeDagSandbox("sakti-dag-run-recovery-failed-");
    try {
      await run(
        sandbox.scheduler.startDagRun({
          missionId: sandbox.context.missionId,
          mode: "dag",
          tasks: [
            {
              description: "Create alpha.ts",
              key: "a",
              maxRetries: 1,
              title: "Alpha",
            },
          ],
        })
      );

      await run(sandbox.scheduler.recoverActiveRunsOnStartup());

      expect(newestAttempt(sandbox, "a").status).toBe("interrupted");
      expect(taskByKey(sandbox, "a").status).toBe("running");
      expect(sandbox.snapshot()?.run.status).toBe("interrupted");
    } finally {
      sandbox.dispose();
    }
  });
});
