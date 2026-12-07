import type { WorkspaceRowDto } from "@sakti-code/server";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import { activeTabId, agentTabTarget, resetTabs, tabs } from "~/domains/tabs/stores/tabs-store";

import { OrchestratorDag } from "../components/orchestrator-dag";
import {
  resetWorkspaces,
  setActiveWorkspaceId,
  setMissionOrchestrationSnapshot,
  setProjectWorkspaces,
} from "../stores/workspace-store";

const projectId = "sakti-code";
const missionId = `${projectId}:timeline-divider`;

const buildMission: WorkspaceRowDto = {
  baseBranch: "main",
  branch: "sakti/timeline-divider",
  goal: "Ship divider",
  id: missionId,
  kind: "mission",
  name: "Timeline Divider",
  overridesProfile: false,
  pendingApproval: null,
  phase: "build",
  projectId,
  reviewRound: 0,
  specSummary: "Spec",
  status: "in_progress",
  worktreePath: "/tmp/wt",
};

describe(OrchestratorDag, () => {
  beforeEach(() => {
    resetWorkspaces();
    resetTabs();
    setActiveProjectId(projectId);
    setProjectWorkspaces(projectId, [buildMission]);
    setActiveWorkspaceId(missionId);
    flush();
  });

  it("renders Leader -> Worker -> Verify DAG and opens an agent tab on node click", async () => {
    render(() => <OrchestratorDag />);

    expect(screen.getByTestId("orchestrator-dag")).toBeTruthy();
    expect(screen.getByTestId("dag-node-leader")).toBeTruthy();
    expect(screen.getByTestId("dag-node-worker-1")).toBeTruthy();
    expect(screen.getByTestId("dag-node-verify")).toBeTruthy();

    await fireEvent.click(screen.getByTestId("dag-node-worker-1"));

    expect(activeTabId()).toBe("agent:worker-1");
    expect(tabs().some((tab) => tab.id === "agent:worker-1")).toBe(true);
    expect(agentTabTarget("agent:worker-1")).toMatchObject({
      id: "worker-1",
      missionStep: "build",
      title: "Build · Worker",
      workspaceId: missionId,
    });
  });

  it("reflects live server orchestration updates including struggling alerts", () => {
    setMissionOrchestrationSnapshot({
      edges: [
        { from: "leader", state: "active-amber", to: "worker-1" },
        { from: "worker-1", state: "waiting", to: "verify" },
      ],
      mode: "seq",
      nodes: [
        {
          branch: "sakti/timeline-divider",
          detail: "Spec",
          id: "leader",
          missionStep: "specify",
          role: "leader",
          status: "done",
          subtitle: "Plan & Spec",
          title: "Specify · Leader",
        },
        {
          branch: "sakti/timeline-divider",
          detail: "Ship divider",
          health: "struggling",
          id: "worker-1",
          lastAlert: "3x test fail",
          missionStep: "build",
          role: "worker",
          status: "active",
          subtitle: "1 Worker · Sequential",
          title: "Build · Worker",
          workerWorkspaceId: missionId,
        },
        {
          branch: "sakti/timeline-divider",
          detail: null,
          id: "verify",
          missionStep: "review",
          role: "verify",
          status: "waiting",
          subtitle: "Adversarial Review",
          title: "Verify · Judge",
        },
      ],
      phase: "workers",
      workspaceId: missionId,
    });
    flush();

    render(() => <OrchestratorDag />);

    expect(screen.getByText("3x test fail")).toBeTruthy();
  });

  it("stays hidden for an Onboarding Mission even when a snapshot exists", () => {
    const onboardingId = `${projectId}:project-onboarding`;
    setProjectWorkspaces(projectId, [
      {
        baseBranch: "main",
        branch: "main",
        goal: "Set up git, AGENTS.md, and .agents/scripts.json.",
        id: onboardingId,
        kind: "mission",
        name: "Project Onboarding",
        overridesProfile: false,
        pendingApproval: null,
        phase: "onboarding",
        projectId,
        reviewRound: 0,
        specSummary: null,
        status: "in_progress",
        workflow: "onboarding",
        worktreePath: null,
      },
    ]);
    setActiveWorkspaceId(onboardingId);
    setMissionOrchestrationSnapshot({
      edges: [],
      mode: "seq",
      nodes: [],
      phase: "done",
      workspaceId: onboardingId,
    });
    flush();

    render(() => <OrchestratorDag />);

    expect(screen.queryByTestId("orchestrator-dag")).toBeNull();
  });
});
