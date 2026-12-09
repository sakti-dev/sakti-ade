import { describe, expect, it } from "vite-plus/test";

import {
  buildBuildPrompt,
  buildContractFreezePrompt,
  buildMissionDirective,
} from "../mission-prompts.ts";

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

describe("orchestration discipline reaches every leader prompt", () => {
  const missionContext = {
    baseBranch: "main",
    branchName: "sakti/auth-slice",
    goal: "Ship the auth slice",
    missionSlug: "auth-slice",
    name: "Auth Slice",
    specSummary: "Add an auth factory and its tests.",
    worktreePath: null,
  } as const;

  // A dag-mode Leader receives `buildMissionDirective("build")` or
  // `buildBuildPrompt`; a max-mode Leader receives the Contract Freeze prompt.
  // Every one of them can call `manage_task`, so every one must read the rules.
  const leaders = [
    { build: () => buildMissionDirective("build", missionContext), name: "dag directive" },
    { build: () => buildBuildPrompt(missionContext), name: "dag build prompt" },
    { build: () => buildBuildPrompt(missionContext, "fix the types"), name: "dag review loop" },
    { build: () => buildContractFreezePrompt(contractFreezeInput), name: "max contract freeze" },
  ] as const;

  for (const leader of leaders) {
    it(`includes the discipline section in the ${leader.name}`, () => {
      const prompt = leader.build();

      expect(prompt).toContain("## Orchestration discipline");
      expect(prompt).toContain("`manage_task retry` works on `failed` tasks only");
      expect(prompt).toContain(
        'After an app restart a run reads "interrupted": nothing you do can restart it — tell the user to press Resume All, which continues interrupted workers in place.'
      );
    });
  }
});
