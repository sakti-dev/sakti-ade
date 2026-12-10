import type { WorkspaceRowDto } from "@sakti-code/server";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { resumeMission } from "~/domains/chat/stores/chat-store";
import { setActiveProjectId } from "~/domains/project/stores/project-store";
import { activeTabId, agentTabTarget, resetTabs, tabs } from "~/domains/tabs/stores/tabs-store";

import { OrchestratorDag } from "../components/orchestrator-dag";
import {
  resetWorkspaces,
  setActiveWorkspaceId,
  setMissionOrchestrationSnapshot,
  setProjectWorkspaces,
} from "../stores/workspace-store";

vi.mock("~/domains/chat/stores/chat-store", () => ({
  resumeMission: vi.fn(),
}));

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
  verifyRound: 0,
  specSummary: "Spec",
  status: "in_progress",
  worktreePath: "/tmp/wt",
};

/** Two parallel Work Slices with **Todos**: `worker-1` mid-flight, `worker-2` fully checked. */
const seedTodoSlices = (): void => {
  setMissionOrchestrationSnapshot({
    edges: [
      { from: "leader", state: "done", to: "worker-1" },
      { from: "leader", state: "active", to: "worker-2" },
      { from: "worker-1", state: "waiting", to: "verify" },
      { from: "worker-2", state: "waiting", to: "verify" },
    ],
    mode: "max",
    nodes: [
      {
        branch: "sakti/timeline-divider",
        detail: "Plan",
        id: "leader",
        missionStep: "specify",
        role: "leader",
        status: "done",
        subtitle: "Plan & Spec",
        title: "Specify · Leader",
      },
      {
        branch: "sakti/timeline-divider",
        detail: "Slice",
        id: "worker-1",
        missionStep: "build",
        role: "worker",
        status: "active",
        subtitle: "DB slice",
        title: "Build · DB",
        todos: [
          { content: "Add todos_json column", status: "completed" },
          { content: "Persist worker todos", status: "completed" },
          { content: "Wire update_todos", status: "in_progress" },
          { content: "Backfill snapshots", status: "pending" },
        ],
      },
      {
        branch: "sakti/timeline-divider",
        detail: "Slice",
        id: "worker-2",
        missionStep: "build",
        role: "worker",
        status: "done",
        subtitle: "API slice",
        title: "Build · API",
        todos: [
          { content: "Expose todos DTO", status: "completed" },
          { content: "Broadcast snapshot", status: "completed" },
        ],
      },
      {
        branch: "sakti/timeline-divider",
        detail: null,
        id: "verify",
        missionStep: "verify",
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
    expect(screen.queryByTestId("dag-node-attempt-worker-1")).toBeNull();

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

  it("reflects live orchestration health, attempt, and steering edge state", () => {
    setMissionOrchestrationSnapshot({
      edges: [
        { from: "leader", state: "active-amber", to: "worker-1" },
        { from: "worker-1", state: "steering", to: "verify" },
        { from: "leader", state: "waiting", to: "verify" },
      ],
      mode: "dag",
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
          attemptNumber: 2,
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
          missionStep: "verify",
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

    const { container } = render(() => <OrchestratorDag />);

    const alertBadge = screen.getByTestId("dag-node-status-worker-1");
    expect(alertBadge.textContent).toBe("3x test fail");
    expect(alertBadge.className).toContain("text-warning");
    expect(alertBadge.className).toContain("border-warning/50");
    expect(screen.getByTestId("dag-node-attempt-worker-1").textContent).toBe("#2");

    // `steering` reads as a violet wire, distinct from dashed `waiting` and faded `done`.
    const steeringEdge = container.querySelector('[data-state="steering"]');
    expect(steeringEdge?.getAttribute("class")).toContain("stroke-violet-500/55");
    expect(steeringEdge?.getAttribute("stroke-dasharray")).toBeNull();

    const waitingEdge = container.querySelector('[data-state="waiting"]');
    expect(waitingEdge?.getAttribute("stroke-dasharray")).toBe("4 4");
  });

  it("stays hidden for an Onboarding Mission even when a snapshot exists", () => {
    const onboardingId = `${projectId}:project-onboarding`;
    setProjectWorkspaces(projectId, [
      {
        baseBranch: "main",
        branch: "main",
        goal: "Set up git, AGENTS.md, and .agents/sakti.json.",
        id: onboardingId,
        kind: "mission",
        name: "Project Onboarding",
        overridesProfile: false,
        pendingApproval: null,
        phase: "onboarding",
        projectId,
        verifyRound: 0,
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

  it("renders Todos progress on each Work Slice card", () => {
    seedTodoSlices();

    render(() => <OrchestratorDag />);

    expect(screen.getByTestId("dag-node-todos-progress-worker-1").textContent).toBe("2/4 todos");
    expect(screen.getByTestId("dag-node-todos-progress-worker-1").className).toContain(
      "text-muted-foreground",
    );
    expect(screen.getByTestId("dag-node-todos-progress-worker-2").textContent).toBe("2/2 todos");
    expect(screen.getByTestId("dag-node-todos-progress-worker-2").className).toContain(
      "text-success",
    );
    // A node without Todos keeps the card bare.
    expect(screen.queryByTestId("dag-node-todos-verify")).toBeNull();
  });

  it("renders each Todo step with its status indicator", () => {
    seedTodoSlices();

    render(() => <OrchestratorDag />);

    const statuses = [0, 1, 2, 3].map(
      (index) => screen.getByTestId(`dag-node-todo-worker-1-${index}`).dataset.status,
    );
    expect(statuses).toStrictEqual(["completed", "completed", "in_progress", "pending"]);
    expect(screen.getByTestId("dag-node-todo-worker-1-2").textContent).toContain("Wire update_todos");
    // Done steps carry a check glyph, queued steps keep a bare ring.
    expect(screen.getByTestId("dag-node-todo-worker-1-0").querySelector("svg")).toBeTruthy();
    expect(screen.getByTestId("dag-node-todo-worker-1-3").querySelector("svg")).toBeFalsy();
  });

  it("keeps the SVG wires when Todo cards grow the node rows", () => {
    seedTodoSlices();

    const { container } = render(() => <OrchestratorDag />);

    expect(container.querySelectorAll("path[d]").length).toBeGreaterThanOrEqual(4);
  });

  it("renders no Todos UI when node.todos is omitted or empty", () => {
    setMissionOrchestrationSnapshot({
      edges: [{ from: "leader", state: "active", to: "worker-1" }],
      mode: "max",
      nodes: [
        {
          branch: "sakti/timeline-divider",
          detail: "Plan",
          id: "leader",
          missionStep: "specify",
          role: "leader",
          status: "done",
          subtitle: "Plan & Spec",
          title: "Specify · Leader",
        },
        {
          branch: "sakti/timeline-divider",
          detail: "Slice",
          id: "worker-1",
          missionStep: "build",
          role: "worker",
          status: "active",
          subtitle: "Omitted todos",
          title: "Build · Omitted",
        },
        {
          branch: "sakti/timeline-divider",
          detail: "Slice",
          id: "worker-2",
          missionStep: "build",
          role: "worker",
          status: "waiting",
          subtitle: "Empty todos",
          title: "Build · Empty",
          todos: [],
        },
      ],
      phase: "workers",
      workspaceId: missionId,
    });
    flush();

    const { container } = render(() => <OrchestratorDag />);

    expect(screen.getByTestId("dag-node-worker-1")).toBeTruthy();
    expect(screen.getByTestId("dag-node-worker-2")).toBeTruthy();
    expect(container.querySelectorAll('[data-testid^="dag-node-todos"]')).toHaveLength(0);
  });

  it("shows an Interrupted badge and resumes the preserved run with Resume All", async () => {
    vi.mocked(resumeMission).mockClear();
    setMissionOrchestrationSnapshot({
      edges: [],
      mode: "dag",
      nodes: [
        {
          branch: "sakti/timeline-divider",
          detail: "Slice",
          id: "worker-1",
          missionStep: "build",
          role: "worker",
          status: "interrupted",
          subtitle: "attempt 1 · interrupted",
          title: "Build · DB",
        },
      ],
      phase: "workers",
      workspaceId: missionId,
    });
    flush();

    render(() => <OrchestratorDag />);

    const badge = screen.getByTestId("dag-node-status-worker-1");
    expect(badge.textContent).toBe("Interrupted");
    expect(badge.className).toContain("text-warning");
    expect(screen.queryByTestId("dag-retry-failed")).toBeNull();
    await fireEvent.click(screen.getByTestId("dag-resume-all"));
    expect(resumeMission).toHaveBeenCalledWith(missionId);
  });

  it("offers Resume All for a held review when the worker is already done", async () => {
    vi.mocked(resumeMission).mockClear();
    setMissionOrchestrationSnapshot({
      awaitingResume: true,
      edges: [],
      mode: "dag",
      nodes: [{
        branch: "sakti/build",
        detail: "Merged",
        id: "worker-1",
        missionStep: "build",
        role: "worker",
        status: "done",
        subtitle: "Merged",
        title: "Build",
      }],
      phase: "workers",
      workspaceId: missionId,
    });
    flush();
    render(() => <OrchestratorDag />);
    expect(resumeMission).not.toHaveBeenCalled();
    await fireEvent.click(screen.getByTestId("dag-resume-all"));
    expect(resumeMission).toHaveBeenCalledWith(missionId);
  });

  it("offers Retry failed only for a wedged run and revives it on click", async () => {
    // Healthy run: no failed node, so the retry affordance stays hidden.
    seedTodoSlices();
    render(() => <OrchestratorDag />);
    expect(screen.queryByTestId("dag-retry-failed")).toBeNull();

    // A circuit-broken task marks the run wedged: the button appears and
    // clicking it asks the server to resume the Mission's run.
    seedTodoSlices();
    setMissionOrchestrationSnapshot({
      edges: [],
      mode: "dag",
      nodes: [
        {
          branch: "sakti/timeline-divider",
          detail: "Slice",
          id: "worker-1",
          missionStep: "build",
          role: "worker",
          status: "failed",
          subtitle: "DB slice",
          title: "Build · DB",
        },
      ],
      phase: "workers",
      workspaceId: missionId,
    });
    flush();
    await fireEvent.click(screen.getByTestId("dag-retry-failed"));
    expect(resumeMission).toHaveBeenCalledWith(missionId);
  });
});
