import type {
  MissionApprovalDto,
  MissionOrchestrationSnapshotDto,
  MissionPhase,
  OrchestratorEdgeState,
  OrchestratorNodeStatus,
} from "../protocol.ts";

export interface SequentialOrchestrationInput {
  readonly id: string;
  readonly branch: string | null;
  readonly goal: string | null;
  readonly specSummary: string | null;
  readonly phase: MissionPhase;
  readonly status: "todo" | "in_progress" | "in_review" | "done" | "archived";
  readonly verifyRound: number;
  readonly approval: MissionApprovalDto | null;
}

const PHASE_TO_GRAPH_PHASE: Record<MissionPhase, MissionOrchestrationSnapshotDto["phase"]> = {
  build: "workers",
  done: "done",
  // Onboarding never runs the specify -> build -> verify -> merge pipeline;
  // the desktop hides the DAG for `workflow === "onboarding"`.
  onboarding: "specify",
  verify: "verify",
  specify: "specify",
};

const WORKER_STATUS_BY_PHASE: Record<MissionPhase, OrchestratorNodeStatus> = {
  build: "active",
  done: "done",
  onboarding: "waiting",
  verify: "done",
  specify: "waiting",
};

const VERIFY_STATUS_BY_PHASE: Record<MissionPhase, OrchestratorNodeStatus> = {
  build: "waiting",
  done: "done",
  onboarding: "waiting",
  verify: "active",
  specify: "waiting",
};

const EDGE_STATE_BY_TARGET: Record<OrchestratorNodeStatus, OrchestratorEdgeState> = {
  active: "active",
  done: "done",
  failed: "active-amber",
  interrupted: "active-amber",
  parked: "active-amber",
  waiting: "waiting",
};

/**
 * Builds the shared Phase 1 `seq` Orchestrator DAG snapshot from a Mission's
 * lifecycle state so server broadcasts and desktop fallback synthesis stay
 * identical without duplicating logic.
 */
export const buildSequentialOrchestrationSnapshot = (
  input: SequentialOrchestrationInput,
): MissionOrchestrationSnapshotDto => {
  const effectivePhase: MissionPhase = input.status === "done" ? "done" : input.phase;
  const leaderStatus: OrchestratorNodeStatus = effectivePhase === "specify" ? "active" : "done";
  const workerStatus = WORKER_STATUS_BY_PHASE[effectivePhase];
  const verifyStatus = VERIFY_STATUS_BY_PHASE[effectivePhase];

  return {
    edges: [
      {
        from: "leader",
        state: EDGE_STATE_BY_TARGET[workerStatus],
        to: "worker-1",
      },
      {
        from: "worker-1",
        state: EDGE_STATE_BY_TARGET[verifyStatus],
        to: "verify",
      },
    ],
    mode: "seq",
    nodes: [
      {
        branch: input.branch,
        detail: input.specSummary ?? input.goal,
        id: "leader",
        missionStep: "specify",
        role: "leader",
        status: leaderStatus,
        subtitle:
          input.approval?.kind === "approve_build" ? "Awaiting Build Approval" : "Plan & Spec",
        title: "Specify · Leader",
      },
      {
        branch: input.branch,
        detail: input.goal,
        id: "worker-1",
        missionStep: "build",
        role: "worker",
        status: workerStatus,
        subtitle: "1 Worker · Sequential",
        title: "Build · Worker",
        workerWorkspaceId: input.id,
      },
      {
        branch: input.branch,
        detail: input.verifyRound > 0 ? `Adversarial Review round ${input.verifyRound}` : null,
        id: "verify",
        missionStep: "verify",
        role: "verify",
        status: verifyStatus,
        subtitle: input.status === "in_review" ? "Ready for Merge" : "Adversarial Review",
        title: "Verify · Judge",
      },
    ],
    phase: PHASE_TO_GRAPH_PHASE[effectivePhase],
    workspaceId: input.id,
  };
};
