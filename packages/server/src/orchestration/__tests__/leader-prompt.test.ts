import { describe, expect, it } from "vite-plus/test";

import {
  buildInterventionBriefPrompt,
  buildLeaderEscalationPrompt,
  buildLeaderQuestionPrompt,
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
