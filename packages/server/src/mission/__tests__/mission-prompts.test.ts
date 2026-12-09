import { describe, expect, it } from "vite-plus/test";

import { buildContractFreezePrompt } from "../mission-prompts.ts";

const contractFreezeInput = {
  context: {
    baseBranch: "main",
    branchName: "sakti/auth-slice",
    goal: "Ship the auth slice",
    missionSlug: "auth-slice",
    name: "Auth Slice",
    specSummary: "Add an auth factory and its tests.",
    worktreePath: null,
  },
  edges: [],
  tasks: [],
} as const;

describe("leader prompt instruction contract", () => {
  it("teaches the orchestration discipline alongside the tool descriptions", () => {
    const prompt = buildContractFreezePrompt(contractFreezeInput);

    expect(prompt).toContain("## Orchestration discipline");
    expect(prompt).toContain(
      "Never retry a `starting`, `running`, or `parked` task: its worker is live"
    );
    expect(prompt).toContain("`manage_task retry` works on `failed` tasks only");
    expect(prompt).toContain("answer a parked worker with `message_worker`");
    expect(prompt).toContain(
      "Re-checking a worker is a new `orchestration_status` call"
    );
  });

  it("keeps the discipline section within the MCP tool instructions", () => {
    const prompt = buildContractFreezePrompt(contractFreezeInput);
    const disciplineIndex = prompt.indexOf("## Orchestration discipline");
    const toolIndex = prompt.indexOf("How to Call Sakti MCP Tools");

    expect(toolIndex).toBeGreaterThan(-1);
    expect(disciplineIndex).toBeGreaterThan(toolIndex);
  });
});
