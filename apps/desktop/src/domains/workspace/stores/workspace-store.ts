import { buildSequentialOrchestrationSnapshot } from "@sakti-code/server/orchestration-snapshot";
import type {
  BuildExecutionMode,
  MissionApprovalDto,
  MissionOrchestrationSnapshotDto,
  MissionPhase,
  MissionWorkflow,
  WorkspaceRowDto,
} from "@sakti-code/server";
import { createMemo, createSignal, flush } from "solid-js";

import { activeProjectId } from "~/domains/project/stores/project-store";
import { runMissionAction } from "~/shared/lib/server-api";
import type { MissionActionRoute } from "~/shared/lib/server-api";

export type MissionStatus = "todo" | "in_progress" | "in_review" | "done";
export type WorkspaceRowStatus = MissionStatus | "archived";

export const MISSION_STATUSES: readonly MissionStatus[] = [
  "todo",
  "in_progress",
  "in_review",
  "done",
];

export const MISSION_STATUS_LABELS: Record<MissionStatus, string> = {
  in_progress: "In Progress",
  in_review: "In Review",
  todo: "Todo",
  done: "Done",
};

export type AgentStatus = "idle" | "running" | "stopped" | "error";

export interface Mission {
  /** Server workspace id — also the chat context key for this workspace. */
  id: string;
  name: string;
  branch: string | null;
  status: MissionStatus;
  goal?: string;
  agentStatus?: AgentStatus;
  worktreePath?: string | null;
  /** Lifecycle phase; `specify` covers the Approve to Build gate. */
  phase: MissionPhase;
  workflow?: MissionWorkflow;
  specSummary: string | null;
  verifyRound: number;
  /** Non-null while the Mission is paused at Approve to Build. */
  approval: MissionApprovalDto | null;
}

export type ActiveWorkspace = { type: "plan" } | { type: "mission"; mission: Mission };

export interface ProjectWorkspaces {
  /** Server workspace id of the pinned Plan workspace. */
  planWorkspaceId: string;
  /** Staged Approve Mission gate on the Plan workspace, if any. */
  planApproval?: MissionApprovalDto | null;
  missions: Mission[];
  archived: Mission[];
  /** Verbatim selection; resolved against missions/plan when read. */
  activeWorkspaceId: string | null;
}

/** The server auto-creates `<projectId>:plan` for every registered project. */
export const planWorkspaceIdFor = (projectId: string): string => `${projectId}:plan`;

const toMission = (row: WorkspaceRowDto): Mission => ({
  approval: row.pendingApproval,
  branch: row.branch,
  id: row.id,
  name: row.name,
  phase: row.phase,
  workflow: row.workflow ?? "full",
  verifyRound: row.verifyRound,
  specSummary: row.specSummary,
  ...(row.goal === null ? {} : { goal: row.goal }),
  ...(row.worktreePath === null ? {} : { worktreePath: row.worktreePath }),
  status: row.status === "archived" ? "done" : row.status,
});

const defaultState = (projectId: string): ProjectWorkspaces => ({
  activeWorkspaceId: null,
  archived: [],
  missions: [],
  planApproval: null,
  planWorkspaceId: planWorkspaceIdFor(projectId),
});

const [workspacesByProject, setWorkspacesByProject] = createSignal<
  Record<string, ProjectWorkspaces>
>({});
const [proposalBaseBranches, setProposalBaseBranches] = createSignal<Record<string, string>>({});

const proposalBaseBranchFor = (planId: string, fallback: string): string =>
  proposalBaseBranches()[planId] ?? fallback;

const clearProposalBaseBranch = (planId: string): void => {
  flush(() => {
    setProposalBaseBranches((prev) => {
      if (prev[planId] === undefined) {
        return prev;
      }
      const next = { ...prev };
      delete next[planId];
      return next;
    });
  });
};

const setProposalBaseBranch = (planId: string, branch: string): void => {
  flush(() => {
    setProposalBaseBranches((prev) => ({ ...prev, [planId]: branch }));
  });
};

const updateActiveProjectWorkspaces = (
  update: (workspaces: ProjectWorkspaces) => ProjectWorkspaces,
): void => {
  const projectId = activeProjectId();
  setWorkspacesByProject((prev) => {
    const current = prev[projectId] ?? defaultState(projectId);
    return { ...prev, [projectId]: update(current) };
  });
};

const projectWorkspaces = createMemo<ProjectWorkspaces>(() => {
  const projectId = activeProjectId();
  return workspacesByProject()[projectId] ?? defaultState(projectId);
});

const planWorkspaceId = createMemo(() => projectWorkspaces().planWorkspaceId);
const planApproval = createMemo<MissionApprovalDto | null>(
  () => projectWorkspaces().planApproval ?? null,
);

const resolveActiveWorkspaceId = (state: ProjectWorkspaces): string => {
  const id = state.activeWorkspaceId;
  if (
    id !== null &&
    (id === state.planWorkspaceId ||
      state.missions.some((mission) => mission.id === id) ||
      state.archived.some((mission) => mission.id === id))
  ) {
    return id;
  }
  return state.planWorkspaceId;
};

const missions = createMemo(() => projectWorkspaces().missions);
const archivedMissions = createMemo(() => projectWorkspaces().archived);

const activeWorkspaceId = createMemo(() => resolveActiveWorkspaceId(projectWorkspaces()));

const activeWorkspace = createMemo<ActiveWorkspace>(() => {
  const state = projectWorkspaces();
  const id = resolveActiveWorkspaceId(state);
  if (id === state.planWorkspaceId) {
    return { type: "plan" };
  }
  const mission = [...state.missions, ...state.archived].find((candidate) => candidate.id === id);
  return mission ? { type: "mission", mission } : { type: "plan" };
});

const setActiveWorkspaceId = (workspaceId: string): void => {
  flush(() => {
    updateActiveProjectWorkspaces((workspaces) => ({
      ...workspaces,
      activeWorkspaceId: workspaceId,
    }));
  });
};

const addMission = (mission: Mission): void => {
  flush(() => {
    updateActiveProjectWorkspaces((workspaces) => ({
      ...workspaces,
      missions: [...workspaces.missions, mission],
      activeWorkspaceId: mission.id,
    }));
  });
};

const archiveMission = (missionId: string): void => {
  flush(() => {
    updateActiveProjectWorkspaces((workspaces) => {
      const mission = workspaces.missions.find((m) => m.id === missionId);
      if (!mission) {
        return workspaces;
      }
      return {
        ...workspaces,
        missions: workspaces.missions.filter((m) => m.id !== missionId),
        archived: [...workspaces.archived, mission],
        activeWorkspaceId:
          workspaces.activeWorkspaceId === missionId ? null : workspaces.activeWorkspaceId,
      };
    });
  });
};

/** Applies the server's workspaces for one project, keeping a still-valid active id. */
const setProjectWorkspaces = (projectId: string, rows: readonly WorkspaceRowDto[]): void => {
  const plan = rows.find((row) => row.kind === "plan");
  const missionRows = rows.filter((row) => row.kind === "mission" && row.status !== "archived");
  const archivedRows = rows.filter((row) => row.status === "archived");
  const planId = plan?.id ?? planWorkspaceIdFor(projectId);
  setWorkspacesByProject((prev) => {
    const current = prev[projectId];
    const active = current?.activeWorkspaceId ?? null;
    const stillValid =
      active !== null &&
      (active === planId ||
        missionRows.some((row) => row.id === active) ||
        archivedRows.some((row) => row.id === active));
    return {
      ...prev,
      [projectId]: {
        activeWorkspaceId: stillValid ? active : planId,
        archived: archivedRows.map(toMission),
        missions: missionRows.map(toMission),
        planApproval: plan?.pendingApproval ?? null,
        planWorkspaceId: planId,
      },
    };
  });
};

/** Per-Mission inline feedback: merge conflicts and action failures. */
export interface MissionFeedback {
  readonly message: string;
  readonly tone: "error" | "conflict";
}

const [missionFeedbackByWorkspace, setMissionFeedbackByWorkspace] = createSignal<
  Record<string, MissionFeedback>
>({});

const [pendingMissionAction, setPendingMissionAction] = createSignal<
  Record<string, MissionActionRoute | null>
>({});

const [orchestrationByWorkspace, setOrchestrationByWorkspace] = createSignal<
  Record<string, MissionOrchestrationSnapshotDto>
>({});

const setMissionOrchestrationSnapshot = (snapshot: MissionOrchestrationSnapshotDto): void => {
  flush(() => {
    setOrchestrationByWorkspace((prev) => ({
      ...prev,
      [snapshot.workspaceId]: snapshot,
    }));
  });
};

const orchestrationForMission = (mission: Mission): MissionOrchestrationSnapshotDto =>
  orchestrationByWorkspace()[mission.id] ??
  buildSequentialOrchestrationSnapshot({
    approval: mission.approval,
    branch: mission.branch,
    goal: mission.goal ?? null,
    id: mission.id,
    phase: mission.phase,
    verifyRound: mission.verifyRound,
    specSummary: mission.specSummary,
    status: mission.status,
  });

const missionFeedbackFor = (missionId: string): MissionFeedback | undefined =>
  missionFeedbackByWorkspace()[missionId];

const isMissionActionPending = (missionId: string): boolean =>
  pendingMissionAction()[missionId] != null;

const clearMissionFeedback = (missionId: string): void => {
  flush(() => {
    setMissionFeedbackByWorkspace((prev) => {
      if (prev[missionId] === undefined) {
        return prev;
      }
      const next = { ...prev };
      delete next[missionId];
      return next;
    });
  });
};

const setMissionFeedback = (missionId: string, feedback: MissionFeedback | null): void => {
  flush(() => {
    setMissionFeedbackByWorkspace((prev) => {
      const next = { ...prev };
      if (feedback === null) {
        delete next[missionId];
      } else {
        next[missionId] = feedback;
      }
      return next;
    });
  });
};

/**
 * Merges one server Mission row into the store: advancing phases keeps the
 * same id, and an archived row moves from Missions to the archived list.
 */
const applyMissionRow = (row: WorkspaceRowDto, options?: { readonly activate?: boolean }): void => {
  if (row.kind === "plan") {
    if (row.pendingApproval === null) {
      clearProposalBaseBranch(row.id);
    }
    flush(() => {
      updateActiveProjectWorkspaces((workspaces) => ({
        ...workspaces,
        planApproval: row.pendingApproval,
      }));
    });
    return;
  }
  const mission = toMission(row);
  const archived = row.status === "archived";
  flush(() => {
    updateActiveProjectWorkspaces((workspaces) => {
      const kept = workspaces.missions.filter((m) => m.id !== mission.id);
      const keptArchived = workspaces.archived.filter((m) => m.id !== mission.id);
      const activeWasMission = workspaces.activeWorkspaceId === mission.id;
      const nextActive = archived
        ? activeWasMission
          ? workspaces.planWorkspaceId
          : workspaces.activeWorkspaceId
        : options?.activate === true
          ? mission.id
          : workspaces.activeWorkspaceId;
      return {
        ...workspaces,
        activeWorkspaceId: nextActive,
        archived: archived ? [...keptArchived, mission] : keptArchived,
        missions: archived ? kept : [...kept, mission],
        ...(options?.activate === true ? { planApproval: null } : {}),
      };
    });
  });
};

const setMissionActionPending = (missionId: string, route: MissionActionRoute | null): void => {
  flush(() => {
    setPendingMissionAction((prev) => ({ ...prev, [missionId]: route }));
  });
};

/**
 * Runs one Mission lifecycle action against the server and reconciles the
 * returned row. Conflicts keep the Mission `in_review` and surface inline;
 * failures surface the server's message instead of silently doing nothing.
 */
const performMissionAction = async (
  missionId: string,
  route: MissionActionRoute,
  options?: {
    readonly activateCreatedMission?: boolean;
    readonly baseBranch?: string | undefined;
    readonly commit?: boolean | undefined;
    readonly commitMessage?: string | undefined;
    readonly mode?: BuildExecutionMode | undefined;
  },
): Promise<void> => {
  clearMissionFeedback(missionId);
  setMissionActionPending(missionId, route);
  try {
    const result = await runMissionAction(missionId, route, {
      ...(options?.baseBranch === undefined ? {} : { baseBranch: options.baseBranch }),
      ...(options?.commit === undefined ? {} : { commit: options.commit }),
      ...(options?.commitMessage === undefined
        ? {}
        : { commitMessage: options.commitMessage }),
      mode: options?.mode,
    });
    if (result.mission !== null) {
      if (route === "approve-mission" || route === "dismiss-mission") {
        clearProposalBaseBranch(missionId);
      }
      applyMissionRow(
        result.mission,
        options?.activateCreatedMission === true ? { activate: true } : {},
      );
    }
    if (result.conflict !== null) {
      setMissionFeedback(missionId, {
        message: result.conflict.message,
        tone: "conflict",
      });
      return;
    }
    if (result.error !== null) {
      setMissionFeedback(missionId, { message: result.error, tone: "error" });
    }
  } finally {
    setMissionActionPending(missionId, null);
  }
};

const approveMissionCreation = (planId: string, baseBranch?: string): Promise<void> => {
  const selectedBranch = baseBranch ?? proposalBaseBranches()[planId];
  return performMissionAction(planId, "approve-mission", {
    activateCreatedMission: true,
    baseBranch: selectedBranch,
  });
};

const dismissMissionCreation = (planId: string): Promise<void> =>
  performMissionAction(planId, "dismiss-mission");

const approveMissionBuild = (missionId: string, mode?: BuildExecutionMode): Promise<void> =>
  performMissionAction(missionId, "approve-build", { mode });

const completeMissionMerge = (missionId: string): Promise<void> =>
  performMissionAction(missionId, "complete-merge");

const markMissionDone = (
  missionId: string,
  options?: {
    readonly commit?: boolean | undefined;
    readonly commitMessage?: string | undefined;
  },
): Promise<void> =>
  performMissionAction(missionId, "mark-done", {
    commit: options?.commit,
    commitMessage: options?.commitMessage,
  });

/**
 * Creates (or re-focuses) the project's Onboarding Mission from the Plan
 * workspace and switches the active workspace into it.
 */
const startOnboardingMission = (planId: string): Promise<void> =>
  performMissionAction(planId, "start-onboarding", { activateCreatedMission: true });

const archiveMissionOnServer = (missionId: string): Promise<void> =>
  performMissionAction(missionId, "archive");

const resetWorkspaces = (): void => {
  flush(() => {
    setWorkspacesByProject({});
    setMissionFeedbackByWorkspace({});
    setPendingMissionAction({});
    setOrchestrationByWorkspace({});
    setProposalBaseBranches({});
  });
};

const activeWorkspaceByProject = createMemo<Record<string, string>>(() => {
  const result: Record<string, string> = {};
  for (const [projectId, state] of Object.entries(workspacesByProject())) {
    result[projectId] = resolveActiveWorkspaceId(state);
  }
  return result;
});

/** Applies a persisted session's active workspace ids (verbatim). */
const hydrateActiveWorkspaces = (map: Record<string, string>): void => {
  flush(() => {
    setWorkspacesByProject((prev) => {
      const next = { ...prev };
      for (const [projectId, workspaceId] of Object.entries(map)) {
        if (typeof workspaceId !== "string" || workspaceId.length === 0) {
          continue;
        }
        const state = next[projectId] ?? defaultState(projectId);
        next[projectId] = { ...state, activeWorkspaceId: workspaceId };
      }
      return next;
    });
  });
};

/**
 * Chat context key: the server workspace id of the active workspace. Plan
 * ids follow the server contract `<projectId>:plan` so they resolve before
 * the first server sync lands.
 */
const activeContextKey = (): string => activeWorkspaceId();

export {
  activeContextKey,
  activeWorkspace,
  activeWorkspaceByProject,
  activeWorkspaceId,
  addMission,
  applyMissionRow,
  approveMissionBuild,
  approveMissionCreation,
  archivedMissions,
  archiveMission,
  archiveMissionOnServer,
  clearMissionFeedback,
  completeMissionMerge,
  dismissMissionCreation,
  hydrateActiveWorkspaces,
  isMissionActionPending,
  markMissionDone,
  missionFeedbackFor,
  missions,
  orchestrationForMission,
  planApproval,
  planWorkspaceId,
  proposalBaseBranchFor,
  resetWorkspaces,
  setActiveWorkspaceId,
  setMissionOrchestrationSnapshot,
  setProjectWorkspaces,
  setProposalBaseBranch,
  startOnboardingMission,
};
