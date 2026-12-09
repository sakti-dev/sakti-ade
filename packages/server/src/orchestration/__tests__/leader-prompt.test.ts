import { describe, expect, it } from "vite-plus/test";

import {
  buildInterventionBriefPrompt,
  buildLeaderEscalationPrompt,
  buildLeaderQuestionPrompt,
  buildOrchestrationStatusReport,
} from "../dag-scheduler.ts";

const interventionBase = {
  outOfScopePaths: ["src/auth.ts"],
  reason: "out_of_scope_edits",
  recentErrors: ["tsc failed"],
  summary: "Worker edited 2 times outside its owned paths: src/auth.ts.",
  taskId: "task-1",
  taskKey: "auth",
  taskTitle: "Auth slice",
  workerWorkspaceId: "proj:m:w:auth:2",
} as const;

describe("leader wake prompts", () => {
  it("intervention brief states a running worker owns the code", () => {
    const prompt = buildInterventionBriefPrompt({
      ...interventionBase,
      workerStatus: "running",
    });

    expect(prompt).toContain("Worker status: `running`");
    expect(prompt).toContain("STILL live in its own worktree");
    expect(prompt).toContain("Do NOT implement the task yourself");
    expect(prompt).toContain("conflict with its merge");
    expect(prompt).toContain("orchestration_status");
    expect(prompt).toContain("message_worker");
  });

  it("intervention brief for a live worker does not offer retry and says it is refused", () => {
    const prompt = buildInterventionBriefPrompt({
      ...interventionBase,
      workerStatus: "running",
    });

    expect(prompt).toContain("refused while the worker is live");
    expect(prompt).not.toContain('action: "retry"');
  });

  it("intervention brief for a dead worker still offers retry", () => {
    const prompt = buildInterventionBriefPrompt({
      ...interventionBase,
      workerStatus: "circuit_broken",
    });

    expect(prompt).toContain('action: "retry"');
  });

  it("intervention brief for a dead worker drops the steer option", () => {
    const prompt = buildInterventionBriefPrompt({
      ...interventionBase,
      workerStatus: "circuit_broken",
    });

    expect(prompt).toContain("No worker is running");
    expect(prompt).not.toContain("message_worker");
    expect(prompt).toContain("manage_task");
    expect(prompt).toContain("orchestration_status");
  });

  it("escalation brief forbids implementing the task in the Mission worktree", () => {
    const prompt = buildLeaderEscalationPrompt({
      attempts: 3,
      detail: "turn ended without reporting",
      failedStage: "execution",
      taskId: "task-1",
      taskKey: "auth",
      taskTitle: "Auth slice",
    });

    expect(prompt).toContain("decide, do not implement");
    expect(prompt).toContain(
      "Never code the task yourself in the Mission worktree"
    );
    expect(prompt).toContain("No worker is running");
    expect(prompt).toContain("orchestration_status");
    expect(prompt).toContain("do not call retry repeatedly");
  });

  it("question brief states the worker is parked, not running", () => {
    const prompt = buildLeaderQuestionPrompt({
      kind: "question",
      message: "Should auth export a factory or a constant?",
      taskId: "task-1",
      taskKey: "auth",
      taskTitle: "Auth slice",
    });

    expect(prompt).toContain("parked waiting for your reply");
    expect(prompt).toContain("not running");
    expect(prompt).toContain("orchestration_status");
    expect(prompt).toContain("message_worker");
  });
});

describe("orchestration status report", () => {
  type Snapshot = Parameters<typeof buildOrchestrationStatusReport>[0];

  const makeSnapshot = (overrides: {
    withUiDependency?: boolean;
    status?: string;
    maxConcurrent?: number;
    runStatus?: string;
    attempts?: unknown[];
    messages?: unknown[];
  } = {}) => {
    const startedAt = new Date(Date.now() - 40_000).toISOString();
    const tasks = [
      {
        failureCount: 0,
        id: "t1",
        key: "auth",
        maxRetries: 2,
        status: overrides.status ?? "running",
        title: "Auth slice",
      },
      {
        failureCount: 0,
        id: "t2",
        key: "ui",
        maxRetries: 2,
        status: "ready",
        title: "UI slice",
      },
    ];
    return {
      edges: overrides.withUiDependency === false ? [] : [{ fromTaskId: "t1", toTaskId: "t2" }],
      attempts: overrides.attempts ?? [
        {
          attemptNumber: 1,
          id: "a1",
          lastError: null,
          startedAt,
          status: "starting",
          taskId: "t1",
          workerWorkspaceId: "w1",
        },
      ],
      messages: overrides.messages ?? [
        {
          attemptId: "a1",
          body: "worktree setup: bun install (running)",
          kind: "progress",
          sender: "leader",
        },
      ],
      run: {
        maxConcurrent: overrides.maxConcurrent ?? 3,
        mode: "dag",
        status: overrides.runStatus ?? "running",
      },
      tasks,
    } as unknown as Snapshot;
  };

  it("reports the live attempt's phase, idle budget and the capacity line", () => {
    const report = buildOrchestrationStatusReport(makeSnapshot());

    expect(report).toContain("phase=preparing");
    expect(report).toContain("bun install");
    expect(report).toContain("idle: 40s");
    expect(report).toContain("reaps in");
    expect(report).toContain("free: 2/max: 3 (capacity counts starting+running)");
    expect(report).not.toContain("RUNNING right now");
  });

  it("counts a parked attempt outside capacity", () => {
    const report = buildOrchestrationStatusReport(
      makeSnapshot({
        attempts: [
          {
            attemptNumber: 1,
            id: "a1",
            lastError: null,
            startedAt: new Date(Date.now() - 40_000).toISOString(),
            status: "starting",
            taskId: "t1",
            workerWorkspaceId: "w1",
          },
          {
            attemptNumber: 2,
            id: "a2",
            lastError: null,
            startedAt: new Date(Date.now() - 40_000).toISOString(),
            status: "parked",
            taskId: "t1",
            workerWorkspaceId: "w1",
          },
        ],
        status: "parked",
      }),
    );

    expect(report).toContain("parked: 1 · free: 2/max: 3");
  });

  it("derives a running attempt's idle time and reap budget from its heartbeat", () => {
    const report = buildOrchestrationStatusReport(
      makeSnapshot({
        attempts: [
          {
            attemptNumber: 1,
            heartbeatAt: new Date(Date.now() - 30_000).toISOString(),
            id: "a1",
            lastError: null,
            startedAt: new Date(Date.now() - 600_000).toISOString(),
            status: "running",
            taskId: "t1",
            updatedAt: new Date(Date.now() - 30_000).toISOString(),
            workerWorkspaceId: "w1",
          },
        ],
      }),
    );

    expect(report).toContain("phase=streaming");
    expect(report).toMatch(/idle: 3\d{0,1}s/);
    expect(report).toMatch(/reaps in 17\d{2}s/);
    expect(report).toContain("last activity 30s ago");
  });

  it("names the unmet dependencies of a ready task", () => {
    const report = buildOrchestrationStatusReport(makeSnapshot());

    expect(report).toContain("waiting on: auth");
  });

  it("says a ready task with free capacity is launchable, not waiting", () => {
    const report = buildOrchestrationStatusReport(makeSnapshot({ withUiDependency: false }));

    expect(report).not.toContain("waiting on:");
    expect(report).toContain("ready and launchable");
  });

  it("says a ready task is blocked when every slot is taken", () => {
    const report = buildOrchestrationStatusReport(
      makeSnapshot({ maxConcurrent: 1, withUiDependency: false }),
    );

    expect(report).toContain("ready but not launching: every slot is taken (1/1)");
  });

  it("says a ready task is not scheduled because the run is not schedulable", () => {
    const report = buildOrchestrationStatusReport(
      makeSnapshot({ runStatus: "failed", withUiDependency: false }),
    );

    expect(report).toContain("ready but not launching: the run is failed");
  });

  it("tells the Leader that only the human can resume an interrupted run", () => {
    const report = buildOrchestrationStatusReport(
      makeSnapshot({
        attempts: [
          {
            attemptNumber: 1,
            id: "a1",
            lastError: "server restarted while this worker was running",
            startedAt: new Date().toISOString(),
            status: "interrupted",
            taskId: "t1",
            workerWorkspaceId: "w1",
          },
        ],
        runStatus: "interrupted",
        withUiDependency: false,
      }),
    );

    expect(report).toContain("status=interrupted");
    expect(report).toContain("attempt row: interrupted");
    expect(report).toContain(
      "run interrupted by an app restart — the human must press Resume All; it will continue this task in place"
    );
  });

  it("keeps wake briefs out of the recent run messages", () => {
    const report = buildOrchestrationStatusReport(
      makeSnapshot({
        messages: [
          {
            attemptId: null,
            body: "wake: task `auth` needs you",
            kind: "progress",
            metadataJson: '{"wake":true}',
            sender: "watchdog",
          },
          {
            attemptId: "a1",
            body: "worktree setup: bun install (running)",
            kind: "progress",
            metadataJson: null,
            sender: "worker",
          },
        ],
      }),
    );

    expect(report).not.toContain("wake: task");
    expect(report).toContain("bun install");
  });
});
