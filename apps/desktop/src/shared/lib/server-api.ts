import type {
  AcpRegistryAgentDto,
  BuildExecutionMode,
  ConfigOptionDto,
  FileContentDto,
  FileDiffDto,
  FileDiffScope,
  FileSearchResultDto,
  HarnessAvailabilityDto,
  HarnessVerifyResultDto,
  MissionConflictDto,
  OnboardingStatusDto,
  ProfileDto,
  ProfileRoles,
  ProjectWithWorkspacesDto,
  RegisterHarnessInput,
  ScriptStateDto,
  SettingsProfilesDto,
  TerminalSessionDto,
  WorkspaceBranchesDto,
  WorkspaceFileTreeDto,
  WorkspaceContextDto,
  WorkspaceRowDto,
  WorkspaceScriptsDto,
  WorkspaceSpecFilesDto,
  WorkspaceTerminalsDto,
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
  init?: RequestInit,
): Promise<{ status: number; body: T; error?: string } | null> => {
  if (!config || typeof fetch === "undefined") {
    return null;
  }
  try {
    const response = await fetch(`${config.baseUrl}${path}`, {
      ...init,
      headers: {
        ...(init?.body === undefined ? {} : { "content-type": "application/json" }),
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
        typeof failure?.error === "string" ? failure.error : (failure?.error?.message ?? undefined);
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

/**
 * Registered ACP harnesses plus availability/auth and the cached model
 * catalog (`GET /harnesses`).
 */
export const fetchHarnesses = async (): Promise<readonly HarnessAvailabilityDto[] | null> => {
  const result = await request<{ harnesses: HarnessAvailabilityDto[] }>("/harnesses");
  return result?.body?.harnesses ?? null;
};

/** `POST /harnesses/:id/discover` (**Refresh Models**). */
export const discoverHarnessModels = async (
  harnessId: string,
): Promise<readonly ConfigOptionDto[] | null> => {
  const result = await request<{ configOptions: ConfigOptionDto[] }>(
    `/harnesses/${encodeURIComponent(harnessId)}/discover`,
    { method: "POST" },
  );
  return result?.body?.configOptions ?? null;
};

/** `PUT /harnesses/:id/binary-path`: persists the user override. */
export const setHarnessBinaryPathRequest = async (
  harnessId: string,
  binaryPath: string | null,
): Promise<readonly HarnessAvailabilityDto[] | null> => {
  const result = await request<{ harnesses: HarnessAvailabilityDto[] }>(
    `/harnesses/${encodeURIComponent(harnessId)}/binary-path`,
    {
      body: JSON.stringify({ binaryPath }),
      method: "PUT",
    },
  );
  return result?.body?.harnesses ?? null;
};

/**
 * Narrows wrapped list responses to their record shape: the frozen server
 * surface returns bare arrays while the HTTP routes wrap them as
 * `{ harnesses }` / `{ agents }`.
 */
const isResponseRecord = (body: unknown): body is Record<string, unknown> =>
  typeof body === "object" && body !== null && !Array.isArray(body);

/**
 * Parses install/uninstall responses: the frozen server surface returns a
 * bare availability array, the HTTP routes wrap it as `{ harnesses }`.
 */
const parseHarnessList = (
  body:
    | { readonly harnesses?: readonly HarnessAvailabilityDto[] }
    | readonly HarnessAvailabilityDto[]
    | null,
): readonly HarnessAvailabilityDto[] | null => {
  if (isResponseRecord(body)) {
    return body.harnesses ?? null;
  }
  return Array.isArray(body) ? body : null;
};

/** First actionable failure message: transport error or in-body `error`. */
const requestErrorMessage = (
  transport: string | undefined,
  body: { readonly error?: string | undefined } | null,
): string | undefined => transport ?? body?.error ?? undefined;

/** `GET /harnesses/registry?q=`: ACP Registry agents with install state. */
export const fetchRegistryHarnesses = async (
  query?: string,
): Promise<readonly AcpRegistryAgentDto[] | null> => {
  const trimmed = query?.trim();
  const search =
    trimmed === undefined || trimmed.length === 0 ? "" : `?q=${encodeURIComponent(trimmed)}`;
  const result = await request<
    { readonly agents?: readonly AcpRegistryAgentDto[] } | readonly AcpRegistryAgentDto[] | null
  >(`/harnesses/registry${search}`);
  const body = result?.body ?? null;
  if (isResponseRecord(body)) {
    return body.agents ?? null;
  }
  return Array.isArray(body) ? body : null;
};

/**
 * `POST /harnesses`: registers a Registry agent or a custom ACP command and
 * returns the refreshed availability snapshot.
 */
export const registerHarnessRequest = async (
  input: RegisterHarnessInput,
): Promise<{
  readonly harnesses: readonly HarnessAvailabilityDto[];
  readonly error?: string;
} | null> => {
  const result = await request<{
    readonly harnesses?: readonly HarnessAvailabilityDto[];
    readonly error?: string;
  } | null>("/harnesses", {
    body: JSON.stringify(input),
    method: "POST",
  });
  if (result === null) {
    return null;
  }
  const error = requestErrorMessage(result.error, result.body);
  return {
    harnesses: result.body?.harnesses ?? [],
    ...(error === undefined ? {} : { error }),
  };
};

/** `DELETE /harnesses/:id`: removes a non-builtin provider registration. */
export const unregisterHarnessRequest = async (
  harnessId: string,
): Promise<{
  readonly harnesses: readonly HarnessAvailabilityDto[];
  readonly error?: string;
} | null> => {
  const result = await request<{
    readonly harnesses?: readonly HarnessAvailabilityDto[];
    readonly error?: string;
  } | null>(`/harnesses/${encodeURIComponent(harnessId)}`, {
    method: "DELETE",
  });
  if (result === null) {
    return null;
  }
  const error = requestErrorMessage(result.error, result.body);
  return {
    harnesses: result.body?.harnesses ?? [],
    ...(error === undefined ? {} : { error }),
  };
};

/** `POST /harnesses/:id/install`: starts a managed (app-owned) install. */
export const installHarnessRequest = async (
  harnessId: string,
): Promise<readonly HarnessAvailabilityDto[] | null> => {
  const result = await request<
    | { readonly harnesses?: readonly HarnessAvailabilityDto[] }
    | readonly HarnessAvailabilityDto[]
    | null
  >(`/harnesses/${encodeURIComponent(harnessId)}/install`, {
    method: "POST",
  });
  return parseHarnessList(result?.body ?? null);
};

/** `DELETE /harnesses/:id/install`: removes the managed install. */
export const uninstallHarnessRequest = async (
  harnessId: string,
): Promise<readonly HarnessAvailabilityDto[] | null> => {
  const result = await request<
    | { readonly harnesses?: readonly HarnessAvailabilityDto[] }
    | readonly HarnessAvailabilityDto[]
    | null
  >(`/harnesses/${encodeURIComponent(harnessId)}/install`, {
    method: "DELETE",
  });
  return parseHarnessList(result?.body ?? null);
};

/**
 * `POST /harnesses/:id/verify`: probes override/PATH/managed candidates and
 * returns the per-path diagnostics plus the detected version.
 */
export const verifyHarnessRequest = async (
  harnessId: string,
): Promise<HarnessVerifyResultDto | null> => {
  const result = await request<
    HarnessVerifyResultDto | { readonly result?: HarnessVerifyResultDto } | null
  >(`/harnesses/${encodeURIComponent(harnessId)}/verify`, {
    method: "POST",
  });
  const body = result?.body ?? null;
  if (body !== null && "harnessId" in body) {
    return body;
  }
  return body?.result ?? null;
};

/** `GET /settings/profiles`: every Profile plus the active one. */
export const fetchProfiles = async (): Promise<SettingsProfilesDto | null> => {
  const result = await request<SettingsProfilesDto>("/settings/profiles");
  return result?.body ?? null;
};

export const createProfileRequest = async (input: {
  readonly name: string;
  readonly roles: ProfileRoles;
}): Promise<ProfileDto | null> => {
  const result = await request<{ profile: ProfileDto }>("/settings/profiles", {
    body: JSON.stringify(input),
    method: "POST",
  });
  return result?.body?.profile ?? null;
};

export const updateProfileRequest = async (
  profileId: string,
  input: {
    readonly name?: string;
    readonly roles?: ProfileRoles;
  },
): Promise<ProfileDto | null> => {
  const result = await request<{ profile: ProfileDto }>(
    `/settings/profiles/${encodeURIComponent(profileId)}`,
    { body: JSON.stringify(input), method: "PUT" },
  );
  return result?.body?.profile ?? null;
};

export const deleteProfileRequest = async (profileId: string): Promise<boolean> => {
  const result = await request(`/settings/profiles/${encodeURIComponent(profileId)}`, {
    method: "DELETE",
  });
  return result?.status === 204;
};

export const setActiveProfileRequest = async (
  profileId: string,
): Promise<SettingsProfilesDto | null> => {
  const result = await request<SettingsProfilesDto>("/settings/active-profile", {
    body: JSON.stringify({ profileId }),
    method: "POST",
  });
  return result?.body ?? null;
};

export const fetchProjects = async (): Promise<readonly ProjectWithWorkspacesDto[] | null> => {
  const result = await request<{ projects: ProjectWithWorkspacesDto[] }>("/projects");
  return result?.body?.projects ?? null;
};

export const createProjectRequest = async (
  rootPath: string,
): Promise<ProjectWithWorkspacesDto | null> => {
  const result = await request<{ project: ProjectWithWorkspacesDto }>("/projects", {
    body: JSON.stringify({ rootPath }),
    method: "POST",
  });
  return result?.body?.project ?? null;
};

export const deleteProjectRequest = async (projectId: string): Promise<boolean> => {
  const result = await request(`/projects/${encodeURIComponent(projectId)}`, {
    method: "DELETE",
  });
  return result?.status === 204;
};

/** Shared GET for the plain (non-`files/*`) workspace-scoped read routes. */
const fetchWorkspaceRoute = async <T>(
  workspaceId: string,
  route: "context" | "onboarding" | "scripts" | "terminals",
): Promise<T | null> => {
  const result = await request<T>(`/workspaces/${encodeURIComponent(workspaceId)}/${route}`);
  return result?.body ?? null;
};

export const fetchOnboardingStatus = (workspaceId: string): Promise<OnboardingStatusDto | null> =>
  fetchWorkspaceRoute<OnboardingStatusDto>(workspaceId, "onboarding");

export const fetchWorkspaceScripts = (workspaceId: string): Promise<WorkspaceScriptsDto | null> =>
  fetchWorkspaceRoute<WorkspaceScriptsDto>(workspaceId, "scripts");

export const fetchWorkspaceTerminals = (
  workspaceId: string,
): Promise<WorkspaceTerminalsDto | null> =>
  fetchWorkspaceRoute<WorkspaceTerminalsDto>(workspaceId, "terminals");

export const openWorkspaceTerminal = async (
  workspaceId: string,
  options?: { readonly name?: string; readonly cols?: number; readonly rows?: number },
): Promise<TerminalSessionDto | null> => {
  const result = await request<{ terminal: TerminalSessionDto }>(
    `/workspaces/${encodeURIComponent(workspaceId)}/terminals`,
    {
      body: JSON.stringify(options ?? {}),
      headers: { "content-type": "application/json" },
      method: "POST",
    },
  );
  return result?.body?.terminal ?? null;
};

export const deleteTerminal = async (terminalId: string): Promise<boolean> => {
  const result = await request<{ deleted: boolean }>(
    `/terminals/${encodeURIComponent(terminalId)}`,
    { method: "DELETE" },
  );
  return result?.status === 200;
};

export type ScriptAction = "restart" | "start" | "stop";

export const controlScript = async (
  workspaceId: string,
  scriptName: string,
  action: ScriptAction,
): Promise<ScriptStateDto | null> => {
  const result = await request<{ script: ScriptStateDto }>(
    `/workspaces/${encodeURIComponent(workspaceId)}/scripts/${encodeURIComponent(
      scriptName,
    )}/${action}`,
    { method: "POST" },
  );
  return result?.body?.script ?? null;
};

/** Mission action route suffix; mirrors the server's lifecycle endpoints. */
export type MissionActionRoute =
  | "approve-mission"
  | "dismiss-mission"
  | "approve-build"
  | "complete-merge"
  | "mark-done"
  | "start-onboarding"
  | "archive";

export interface MissionActionResult {
  readonly mission: WorkspaceRowDto | null;
  readonly conflict: MissionConflictDto | null;
  readonly error: string | null;
}

/**
 * Runs one Mission lifecycle action (`Approve Mission`, `Dismiss Mission`,
 * `Approve to Build`, `Complete & Merge`, `Mark Done`, `Archive`). Never
 * throws: callers render `error`/`conflict`.
 */
export const fetchWorkspaceBranches = async (
  workspaceId: string,
): Promise<WorkspaceBranchesDto | null> => {
  const result = await request<WorkspaceBranchesDto>(
    `/workspaces/${encodeURIComponent(workspaceId)}/branches`,
  );
  return result?.body ?? null;
};

/**
 * `GET /workspaces/:id/spec-files`: the Markdown spec/ticket files written to
 * `.agents/missions/<slug>/` in the Mission worktree, already sorted for
 * display. Empty `files` means the Mission has no on-disk spec yet.
 */
export const fetchWorkspaceSpecFiles = async (
  workspaceId: string,
): Promise<WorkspaceSpecFilesDto> => {
  const result = await request<WorkspaceSpecFilesDto>(
    `/workspaces/${encodeURIComponent(workspaceId)}/spec-files`,
  );
  return result?.body ?? { dir: "", files: [] };
};

export const runMissionAction = async (
  workspaceId: string,
  route: MissionActionRoute,
  options?: {
    readonly baseBranch?: string | undefined;
    readonly commit?: boolean | undefined;
    readonly commitMessage?: string | undefined;
    readonly mode?: BuildExecutionMode | undefined;
  },
): Promise<MissionActionResult> => {
  const payload = {
    ...(options?.mode === undefined ? {} : { mode: options.mode }),
    ...(options?.baseBranch === undefined ? {} : { baseBranch: options.baseBranch }),
    ...(options?.commit === undefined ? {} : { commit: options.commit }),
    ...(options?.commitMessage === undefined
      ? {}
      : { commitMessage: options.commitMessage }),
  };
  const hasPayload = Object.keys(payload).length > 0;
  const result = await request<{
    mission: WorkspaceRowDto;
    conflict: MissionConflictDto | null;
  }>(`/workspaces/${encodeURIComponent(workspaceId)}/${route}`, {
    ...(hasPayload ? { body: JSON.stringify(payload) } : {}),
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

/** Shared GET for the workspace-scoped `files/*` routes. */
const fetchWorkspaceFileRoute = async <T>(
  workspaceId: string,
  action: "content" | "diff" | "search" | "tree",
  params: Record<string, string> = {},
): Promise<T | null> => {
  const query = new URLSearchParams(params).toString();
  const result = await request<T>(
    `/workspaces/${encodeURIComponent(workspaceId)}/files/${action}${
      query.length > 0 ? `?${query}` : ""
    }`,
  );
  return result?.body ?? null;
};

/** `GET /workspaces/:id/files/tree`: names, git flags, folder summaries. */
export const fetchWorkspaceFileTree = (workspaceId: string): Promise<WorkspaceFileTreeDto | null> =>
  fetchWorkspaceFileRoute<WorkspaceFileTreeDto>(workspaceId, "tree");

/** `GET /workspaces/:id/files/search?q=`: grouped `rg --json` line hits. */
export const fetchWorkspaceFileSearch = (
  workspaceId: string,
  query: string,
): Promise<FileSearchResultDto | null> =>
  query.trim().length === 0
    ? Promise.resolve({ groups: [], query: "", truncated: false, workspaceId })
    : fetchWorkspaceFileRoute<FileSearchResultDto>(workspaceId, "search", {
        q: query,
      });

/** `GET /workspaces/:id/files/content?path=`: guarded text read. */
export const fetchWorkspaceFileContent = (
  workspaceId: string,
  relativePath: string,
): Promise<FileContentDto | null> =>
  fetchWorkspaceFileRoute<FileContentDto>(workspaceId, "content", {
    path: relativePath,
  });

/** `GET /workspaces/:id/files/diff?path=&scope=`: unified file diff. */
export const fetchWorkspaceFileDiff = (
  workspaceId: string,
  relativePath: string,
  scope: FileDiffScope,
): Promise<FileDiffDto | null> =>
  fetchWorkspaceFileRoute<FileDiffDto>(workspaceId, "diff", {
    path: relativePath,
    scope,
  });

/**
 * `GET /workspaces/:id/context`: discovered instructions, role brief, live ACP
 * commands, canonical SQLite history, and the estimated usage split for the
 * **Context** (**Standard Memory**) pane.
 */
export const fetchWorkspaceContext = (workspaceId: string): Promise<WorkspaceContextDto | null> =>
  fetchWorkspaceRoute<WorkspaceContextDto>(workspaceId, "context");
