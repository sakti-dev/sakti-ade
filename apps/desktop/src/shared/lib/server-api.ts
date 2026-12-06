import type {
  HarnessAvailabilityDto,
  MissionConflictDto,
  OnboardingStatusDto,
  ProjectWithWorkspacesDto,
  ScriptStateDto,
  WorkspaceRowDto,
  WorkspaceScriptsDto,
} from "@sakti-code/server";

import { createLogger } from "./logger";

const apiLogger = createLogger({ domain: "UI", module: "server-api" });

export interface ServerApiConfig {
  readonly baseUrl: string;
  readonly token: string;
}

let config: ServerApiConfig | null = null;

export const setServerApiConfig = (next: ServerApiConfig | null): void => {
  config = next;
};

export const getServerApiConfig = (): ServerApiConfig | null => config;

/**
 * Typed HTTP client for the Effect server. Every call returns `null` when the
 * runtime is unconfigured (tests, browser preview) or the request fails so
 * callers can degrade gracefully instead of blocking the UI.
 */
const request = async <T>(
  path: string,
  init?: RequestInit
): Promise<{ status: number; body: T; error?: string } | null> => {
  if (!config || typeof fetch === "undefined") {
    return null;
  }
  try {
    const response = await fetch(`${config.baseUrl}${path}`, {
      ...init,
      headers: {
        ...(init?.body === undefined
          ? {}
          : { "content-type": "application/json" }),
        authorization: `Bearer ${config.token}`,
        ...init?.headers,
      },
    });
    if (!response.ok) {
      apiLogger.warn("http-request-failed", { path, status: response.status });
      // Mission routes answer `{ error: { code, message } }`; surface the
      // message so the UI can show a real reason instead of a bare status.
      const failure = (await response.json().catch(() => null)) as {
        error?: { message?: string } | string;
      } | null;
      const message =
        typeof failure?.error === "string"
          ? failure.error
          : (failure?.error?.message ?? undefined);
      return {
        body: null as T,
        status: response.status,
        ...(message === undefined ? {} : { error: message }),
      };
    }
    if (response.status === 204) {
      return { body: null as T, status: response.status };
    }
    return { body: (await response.json()) as T, status: response.status };
  } catch (error) {
    apiLogger.error("http-request-error", error, { path });
    return null;
  }
};

/** Registered ACP harnesses plus availability/auth (`GET /harnesses`). */
export const fetchHarnesses = async (): Promise<
  readonly HarnessAvailabilityDto[] | null
> => {
  const result = await request<{ harnesses: HarnessAvailabilityDto[] }>(
    "/harnesses"
  );
  return result?.body?.harnesses ?? null;
};

export const fetchProjects = async (): Promise<
  readonly ProjectWithWorkspacesDto[] | null
> => {
  const result = await request<{ projects: ProjectWithWorkspacesDto[] }>(
    "/projects"
  );
  return result?.body?.projects ?? null;
};

export const createProjectRequest = async (
  rootPath: string
): Promise<ProjectWithWorkspacesDto | null> => {
  const result = await request<{ project: ProjectWithWorkspacesDto }>(
    "/projects",
    {
      body: JSON.stringify({ rootPath }),
      method: "POST",
    }
  );
  return result?.body?.project ?? null;
};

export const deleteProjectRequest = async (
  projectId: string
): Promise<boolean> => {
  const result = await request(`/projects/${encodeURIComponent(projectId)}`, {
    method: "DELETE",
  });
  return result?.status === 204;
};

export const fetchOnboardingStatus = async (
  workspaceId: string
): Promise<OnboardingStatusDto | null> => {
  const result = await request<OnboardingStatusDto>(
    `/workspaces/${encodeURIComponent(workspaceId)}/onboarding`
  );
  return result?.body ?? null;
};

export const fetchWorkspaceScripts = async (
  workspaceId: string
): Promise<WorkspaceScriptsDto | null> => {
  const result = await request<WorkspaceScriptsDto>(
    `/workspaces/${encodeURIComponent(workspaceId)}/scripts`
  );
  return result?.body ?? null;
};

export type ScriptAction = "restart" | "start" | "stop";

export const controlScript = async (
  workspaceId: string,
  scriptName: string,
  action: ScriptAction
): Promise<ScriptStateDto | null> => {
  const result = await request<{ script: ScriptStateDto }>(
    `/workspaces/${encodeURIComponent(workspaceId)}/scripts/${encodeURIComponent(
      scriptName
    )}/${action}`,
    { method: "POST" }
  );
  return result?.body?.script ?? null;
};

/** Mission action route suffix; mirrors the server's lifecycle endpoints. */
export type MissionActionRoute =
  | "approve-build"
  | "complete-merge"
  | "mark-done"
  | "archive";

export interface MissionActionResult {
  readonly mission: WorkspaceRowDto | null;
  readonly conflict: MissionConflictDto | null;
  readonly error: string | null;
}

/**
 * Runs one Mission lifecycle action (`Approve to Build`, `Complete & Merge`,
 * `Mark Done`, `Archive`). Never throws: callers render `error`/`conflict`.
 */
export const runMissionAction = async (
  workspaceId: string,
  route: MissionActionRoute
): Promise<MissionActionResult> => {
  const result = await request<{
    mission: WorkspaceRowDto;
    conflict: MissionConflictDto | null;
  }>(`/workspaces/${encodeURIComponent(workspaceId)}/${route}`, {
    method: "POST",
  });
  if (result === null) {
    return { conflict: null, error: "server unavailable", mission: null };
  }
  return {
    conflict: result.body?.conflict ?? null,
    error: result.error ?? null,
    mission: result.body?.mission ?? null,
  };
};
