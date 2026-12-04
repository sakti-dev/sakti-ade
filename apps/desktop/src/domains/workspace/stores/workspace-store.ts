import { createMemo, createSignal, flush } from "solid-js";

import { activeProjectId } from "~/domains/project/stores/project-store";

export const PLAN_WORKSPACE_ID = "plan";

export const MISSION_STATUSES = [
  "todo",
  "in_progress",
  "in_review",
  "done",
] as const;

export type MissionStatus = (typeof MISSION_STATUSES)[number];

export const MISSION_STATUS_LABELS: Record<MissionStatus, string> = {
  todo: "Todo",
  in_progress: "In Progress",
  in_review: "In Review",
  done: "Done",
};

export type AgentStatus = "idle" | "running" | "stopped" | "error";

export interface Mission {
  id: string;
  name: string;
  goal: string;
  branch: string;
  status: MissionStatus;
  agentStatus?: AgentStatus;
}

export interface ProjectWorkspaces {
  missions: Mission[];
  archived: Mission[];
  activeWorkspaceId: string;
}

export type ActiveWorkspace =
  | { type: "plan" }
  | { type: "mission"; mission: Mission };

const SEED_MISSIONS: Mission[] = [
  {
    id: "mission-session-store",
    name: "Simplify session store",
    goal: "Remove nested tab state so each workspace maps directly to its active session ID.",
    branch: "wt/session-store",
    status: "in_progress",
    agentStatus: "running",
  },
  {
    id: "mission-solid-v2",
    name: "Solid v2 migration",
    goal: "Convert remaining v1 reactivity patterns to solid-js 2.x APIs.",
    branch: "wt/solid-v2",
    status: "in_review",
  },
];

const SEED_ARCHIVED: Mission[] = [
  {
    id: "mission-tailwind-v4",
    name: "Setup Tailwind v4",
    goal: "Wire the Tailwind v4 Vite plugin and design tokens.",
    branch: "wt/tailwind-v4",
    status: "in_review",
  },
];

const createProjectWorkspaces = (): ProjectWorkspaces => ({
  missions: [...SEED_MISSIONS],
  archived: [...SEED_ARCHIVED],
  activeWorkspaceId: PLAN_WORKSPACE_ID,
});

const [workspacesByProject, setWorkspacesByProject] = createSignal<
  Record<string, ProjectWorkspaces>
>({});

const updateActiveProjectWorkspaces = (
  update: (workspaces: ProjectWorkspaces) => ProjectWorkspaces
): void => {
  const projectId = activeProjectId();
  setWorkspacesByProject((prev) => {
    const current = prev[projectId] ?? createProjectWorkspaces();
    return { ...prev, [projectId]: update(current) };
  });
};

const projectWorkspaces = createMemo(() => {
  const stored = workspacesByProject()[activeProjectId()];
  return stored ?? createProjectWorkspaces();
});

const missions = createMemo(() => projectWorkspaces().missions);
const archivedMissions = createMemo(() => projectWorkspaces().archived);
const activeWorkspaceId = createMemo(
  () => projectWorkspaces().activeWorkspaceId
);

const activeWorkspace = createMemo<ActiveWorkspace>(() => {
  const id = activeWorkspaceId();
  if (id === PLAN_WORKSPACE_ID) {
    return { type: "plan" };
  }
  const mission = missions().find((m) => m.id === id);
  return mission ? { type: "mission", mission } : { type: "plan" };
});

const setActiveWorkspaceId = (workspaceId: string): void => {
  flush(() => {
    const known =
      workspaceId === PLAN_WORKSPACE_ID ||
      missions().some((m) => m.id === workspaceId);
    if (!known) {
      return;
    }
    updateActiveProjectWorkspaces((workspaces) => ({
      ...workspaces,
      activeWorkspaceId: workspaceId,
    }));
  });
};

const addMission = (mission: Mission): void => {
  flush(() =>
    updateActiveProjectWorkspaces((workspaces) => ({
      ...workspaces,
      missions: [...workspaces.missions, mission],
      activeWorkspaceId: mission.id,
    }))
  );
};

const archiveMission = (missionId: string): void => {
  flush(() =>
    updateActiveProjectWorkspaces((workspaces) => {
      const mission = workspaces.missions.find((m) => m.id === missionId);
      if (!mission) {
        return workspaces;
      }
      return {
        missions: workspaces.missions.filter((m) => m.id !== missionId),
        archived: [...workspaces.archived, mission],
        activeWorkspaceId:
          workspaces.activeWorkspaceId === missionId
            ? PLAN_WORKSPACE_ID
            : workspaces.activeWorkspaceId,
      };
    })
  );
};

const resetWorkspaces = (): void => {
  flush(() => {
    setWorkspacesByProject({});
  });
};

const activeContextKey = () => `${activeProjectId()}:${activeWorkspaceId()}`;

const activeWorkspaceByProject = createMemo((): Record<string, string> => {
  const result: Record<string, string> = {};
  for (const [projectId, state] of Object.entries(workspacesByProject())) {
    result[projectId] = state.activeWorkspaceId;
  }
  return result;
});

const hydrateActiveWorkspaces = (map: Record<string, string>): void => {
  flush(() => {
    setWorkspacesByProject((prev) => {
      const next = { ...prev };
      for (const [projectId, workspaceId] of Object.entries(map)) {
        if (typeof workspaceId !== "string") {
          continue;
        }
        const workspaces = next[projectId] ?? createProjectWorkspaces();
        const exists =
          workspaceId === PLAN_WORKSPACE_ID ||
          workspaces.missions.some((m) => m.id === workspaceId);
        next[projectId] = {
          ...workspaces,
          activeWorkspaceId: exists ? workspaceId : PLAN_WORKSPACE_ID,
        };
      }
      return next;
    });
  });
};

export {
  activeContextKey,
  activeWorkspace,
  activeWorkspaceByProject,
  activeWorkspaceId,
  addMission,
  archivedMissions,
  archiveMission,
  hydrateActiveWorkspaces,
  missions,
  resetWorkspaces,
  setActiveWorkspaceId,
};
