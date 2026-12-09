import { randomUUID } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";

import * as NodeHttpServer from "@effect/platform-node/NodeHttpServer";
import type { Layer, Scope } from "effect";
import { Effect } from "effect";
import type { HttpServer } from "effect/http";
import { HttpServerRequest, HttpServerResponse } from "effect/http";
import type { HttpServerError, ServeError } from "effect/http/HttpServerError";
import type { ChildProcessSpawner } from "effect/process";
import type { SocketError } from "effect/socket/Socket";

import { warmCodedbIndex } from "../codedb/codedb-index.ts";
import { buildWorkspaceContext } from "../context/workspace-context.ts";
import { readWorkspaceFileContent } from "../files/content.ts";
import { readWorkspaceFileDiff } from "../files/diff.ts";
import { resolveContainedPath } from "../files/paths.ts";
import { searchWorkspaceFiles } from "../files/search.ts";
import { readWorkspaceTree } from "../files/tree.ts";
import type { HistoryError } from "../history/history-store.ts";
import { HistoryStore, planWorkspaceId } from "../history/history-store.ts";
import { ChatHub } from "../hub/chat-hub.ts";
import {
  handleMcpHttpRequest,
  MCP_PATH,
} from "../mcp/mcp-http-server.ts";
import type { McpStreamableHandler } from "../mcp/mcp-http-server.ts";
import type { MissionError } from "../mission/mission-service.ts";
import {
  listMissionSpecFiles,
  missionSlugFromId,
  missionSpecDirRelative,
} from "../mission/spec-files.ts";
import { normalizeProfileRoles } from "../profiles/profile-roles.ts";
import type {
  BuildExecutionMode,
  ClientCommand,
  MissionAction,
  ProfileRoles,
  RegisterHarnessInput,
} from "../protocol.ts";
import { isClientCommand } from "../protocol.ts";
import { ScriptRunner, ScriptRunnerError } from "../scripts/script-runner.ts";
import {
  TerminalError,
  TerminalManager,
} from "../terminal/terminal-manager.ts";
import { inspectOnboarding } from "../workspace/onboarding.ts";
import { listLocalBranches, resolveCurrentBranch } from "../worktree/git.ts";

const textDecoder = new TextDecoder();

/** Late-bound `McpServer.layerHttp` handler; the runtime installs it once built. */
export interface McpHandlerSlot {
  current?: McpStreamableHandler | undefined;
}

export interface ChatServerOptions {
  readonly token: string;
  /**
   * Holder for the built `McpServer.layerHttp` handler. The HTTP server and
   * the MCP transport are built from the same layer graph, so the handler can
   * only be published after the server exists — the slot bridges the two
   * without rebuilding the server on every request.
   */
  readonly mcp?: McpHandlerSlot | undefined;
}

export const makeToken = (): string => randomUUID();

const readToken = (requestUrl: string): string | undefined => {
  const url = new URL(requestUrl, "http://localhost");
  return url.searchParams.get("token") ?? undefined;
};

const isAuthorized = (request: HttpServerRequest.HttpServerRequest, token: string): boolean =>
  readToken(request.url) === token || request.headers["authorization"] === `Bearer ${token}`;

const chunkToCommand = (chunk: string | Uint8Array): ClientCommand | undefined => {
  const text = typeof chunk === "string" ? chunk : textDecoder.decode(chunk);
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    return undefined;
  }
  return isClientCommand(parsed) ? parsed : undefined;
};

const DEFAULT_HISTORY_LIMIT = 50;

const MISSION_ACTION_ROUTES: Record<
  string,
  { readonly action: MissionAction; readonly route: string }
> = {
  "approve-mission": { action: "approve_mission", route: "approve-mission" },
  "dismiss-mission": { action: "dismiss_mission", route: "dismiss-mission" },
  "approve-build": { action: "approve_build", route: "approve-build" },
  "complete-merge": { action: "complete_merge", route: "complete-merge" },
  "mark-done": { action: "mark_done", route: "mark-done" },
  "start-onboarding": { action: "start_onboarding", route: "start-onboarding" },
  archive: { action: "archive", route: "archive" },
};

/**
 * Build mode requested by `approve-build`: `default` when the body omits it,
 * `invalid` when it names a mode the server does not know (a `400`), and
 * `valid` for the three supported modes.
 */
type ApproveBuildModeInput =
  | { readonly kind: "default" }
  | { readonly kind: "invalid"; readonly raw: string }
  | { readonly kind: "valid"; readonly mode: BuildExecutionMode };

const parseApproveBuildMode = (body: unknown): ApproveBuildModeInput => {
  if (typeof body !== "object" || body === null) {
    return { kind: "default" };
  }
  const { mode } = body as { mode?: unknown };
  if (mode === undefined || mode === null) {
    return { kind: "default" };
  }
  if (mode === "seq" || mode === "dag" || mode === "max") {
    return { kind: "valid", mode };
  }
  return { kind: "invalid", raw: typeof mode === "string" ? mode : JSON.stringify(mode) };
};

const parseApproveMissionBaseBranch = (body: unknown): string | undefined => {
  if (typeof body !== "object" || body === null) {
    return undefined;
  }
  const { baseBranch } = body as { baseBranch?: unknown };
  return typeof baseBranch === "string" && baseBranch.trim().length > 0
    ? baseBranch.trim()
    : undefined;
};

const missionErrorStatus = (error: MissionError): number => {
  switch (error.code) {
    case "unknown_workspace":
    case "unknown_mission": {
      return 404;
    }
    case "invalid_input": {
      return 400;
    }
    case "not_a_git_repository":
    case "worktree_creation_failed":
    case "merge_failed": {
      return 422;
    }
    case "invalid_transition":
    case "wrong_workspace_kind":
    case "mission_archived": {
      return 409;
    }
    default: {
      return 500;
    }
  }
};

const jsonWithCors = (body: unknown, status = 200): HttpServerResponse.HttpServerResponse =>
  HttpServerResponse.jsonUnsafe(body, { status }).pipe(
    HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
  );

const notFoundResponse = (message: string): HttpServerResponse.HttpServerResponse =>
  HttpServerResponse.jsonUnsafe({ error: message }, { status: 404 }).pipe(
    HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
  );

const errorResponse = (message: string, status: number): HttpServerResponse.HttpServerResponse =>
  jsonWithCors({ error: message }, status);

const validateProjectRoot = (rootPath: unknown): string | null => {
  if (typeof rootPath !== "string") {
    return null;
  }
  const trimmed = rootPath.trim();
  if (trimmed.length === 0 || !path.isAbsolute(trimmed)) {
    return null;
  }
  try {
    if (!fs.statSync(trimmed).isDirectory()) {
      return null;
    }
  } catch {
    return null;
  }
  return trimmed;
};

const parseProjectBody = (
  body: unknown,
): {
  readonly rootPath: string;
  readonly name?: string;
  readonly defaultBranch?: string | null;
} | null => {
  if (typeof body !== "object" || body === null) {
    return null;
  }
  const rootPath = validateProjectRoot((body as { rootPath?: unknown }).rootPath);
  if (rootPath === null) {
    return null;
  }
  const rawName = (body as { name?: unknown }).name;
  const rawBranch = (body as { defaultBranch?: unknown }).defaultBranch;
  return {
    ...(typeof rawName === "string" && rawName.trim().length > 0 ? { name: rawName.trim() } : {}),
    ...(typeof rawBranch === "string" && rawBranch.trim().length > 0
      ? { defaultBranch: rawBranch.trim() }
      : rawBranch === null
        ? { defaultBranch: null }
        : {}),
    rootPath,
  };
};

/** Profile create/update body: a trimmed name and/or a role matrix. */
const parseProfileBody = (
  body: unknown,
): { readonly name?: string; readonly roles?: ProfileRoles } | null => {
  if (typeof body !== "object" || body === null) {
    return null;
  }
  const rawName = (body as { name?: unknown }).name;
  const rawRoles = (body as { roles?: unknown }).roles;
  const name =
    typeof rawName === "string" && rawName.trim().length > 0 ? rawName.trim() : undefined;
  const roles =
    typeof rawRoles === "object" && rawRoles !== null ? normalizeProfileRoles(rawRoles) : undefined;
  if (name === undefined && roles === undefined) {
    return null;
  }
  return {
    ...(name === undefined ? {} : { name }),
    ...(roles === undefined ? {} : { roles }),
  };
};

/**
 * `POST /harnesses` body: a registry (`registryAgentId`) or custom
 * (`id`/`label`/`command`) provider registration. Semantic validation (empty
 * fields, unknown agents) lives in the hub so errors surface as `400 { error }`.
 */
const parseRegisterHarnessInput = (body: unknown): RegisterHarnessInput | null => {
  if (typeof body !== "object" || body === null) {
    return null;
  }
  const { source } = body as { source?: unknown };
  if (source !== "registry" && source !== "custom") {
    return null;
  }
  const raw = body as Record<string, unknown>;
  const text = (value: unknown): string | undefined =>
    typeof value === "string" && value.trim().length > 0 ? value.trim() : undefined;
  const args = Array.isArray(raw.args)
    ? raw.args.filter((arg): arg is string => typeof arg === "string")
    : undefined;
  return {
    source,
    ...(text(raw.id) === undefined ? {} : { id: text(raw.id) }),
    ...(text(raw.registryAgentId) === undefined
      ? {}
      : { registryAgentId: text(raw.registryAgentId) }),
    ...(text(raw.label) === undefined ? {} : { label: text(raw.label) }),
    ...(text(raw.command) === undefined ? {} : { command: text(raw.command) }),
    ...(args === undefined ? {} : { args }),
    ...(text(raw.dialectId) === undefined ? {} : { dialectId: text(raw.dialectId) }),
  };
};

const scriptRunnerErrorStatus = (error: ScriptRunnerError | HistoryError): number => {
  if (error instanceof ScriptRunnerError) {
    return error.code === "unknown_workspace" || error.code === "unknown_script" ? 404 : 500;
  }
  return 500;
};

const scriptErrorResponse = (
  error: ScriptRunnerError | HistoryError,
): Effect.Effect<HttpServerResponse.HttpServerResponse> =>
  Effect.succeed(
    scriptRunnerErrorStatus(error) === 404
      ? notFoundResponse(error.message)
      : errorResponse(error.message, 500),
  );

const terminalErrorStatus = (error: TerminalError | HistoryError): number => {
  if (error instanceof TerminalError) {
    return error.code === "unknown_workspace" ||
      error.code === "unknown_terminal"
      ? 404
      : 500;
  }
  return 500;
};

const terminalErrorResponse = (
  error: TerminalError | HistoryError,
): Effect.Effect<HttpServerResponse.HttpServerResponse> =>
  Effect.succeed(
    terminalErrorStatus(error) === 404
      ? notFoundResponse(error.message)
      : errorResponse(error.message, 500),
  );

const parseHistoryQuery = (
  url: URL,
): { readonly beforeSeq: number | undefined; readonly limit: number } => {
  const beforeSeqRaw = url.searchParams.get("beforeSeq");
  const limitRaw = url.searchParams.get("limit");
  const beforeSeq = beforeSeqRaw === null ? undefined : Number(beforeSeqRaw);
  const limit = limitRaw === null ? DEFAULT_HISTORY_LIMIT : Number(limitRaw);
  return {
    beforeSeq: beforeSeq !== undefined && Number.isFinite(beforeSeq) ? beforeSeq : undefined,
    limit: Number.isFinite(limit)
      ? Math.min(Math.max(Math.trunc(limit), 1), 200)
      : DEFAULT_HISTORY_LIMIT,
  };
};

/**
 * Registered-provider routes: registry search (`GET /harnesses/registry`),
 * registration (`POST /harnesses`), removal (`DELETE /harnesses/:id`),
 * managed install (`POST|DELETE /harnesses/:id/install`), and verification
 * (`POST /harnesses/:id/verify`). Returns `null` for other routes.
 */
const handleProviderRoutes = (
  request: HttpServerRequest.HttpServerRequest,
  url: URL,
): Effect.Effect<HttpServerResponse.HttpServerResponse | null, never, ChatHub> =>
  Effect.gen(function* handleProviderRoutes() {
    // Registry search for the Providers UI (`GET /harnesses/registry?q=`):
    // agents the installer knows, flagged with their registration state.
    if (url.pathname === "/harnesses/registry" && request.method === "GET") {
      const hub = yield* ChatHub;
      const agents = yield* hub.listRegistryHarnesses(url.searchParams.get("q") ?? undefined);
      return jsonWithCors({ agents });
    }

    // Register a registry or custom ACP provider (`POST /harnesses`).
    if (url.pathname === "/harnesses" && request.method === "POST") {
      const hub = yield* ChatHub;
      const body = yield* request.json.pipe(Effect.catch(() => Effect.succeed(undefined)));
      const input = parseRegisterHarnessInput(body);
      if (input === null) {
        return errorResponse(
          "a harness needs source 'registry' (registryAgentId) or 'custom' (id, label, command)",
          400,
        );
      }
      const result = yield* hub.registerHarness(input);
      if (result.error !== undefined) {
        return errorResponse(result.error, 400);
      }
      return jsonWithCors({ harnesses: result.harnesses });
    }

    // Unregister a provider (`DELETE /harnesses/:id`); built-ins refuse.
    const harnessDeleteMatch = /^\/harnesses\/(?<harnessId>[^/]+)$/u.exec(url.pathname);
    if (harnessDeleteMatch !== null && request.method === "DELETE") {
      const hub = yield* ChatHub;
      const harnessId = decodeURIComponent(harnessDeleteMatch.groups?.harnessId ?? "");
      const result = yield* hub.unregisterHarness(harnessId);
      if (!result.ok) {
        const status = result.error?.startsWith("unknown harness") ? 404 : 400;
        return errorResponse(result.error ?? `cannot unregister harness: ${harnessId}`, status);
      }
      return jsonWithCors({ harnesses: result.harnesses });
    }

    // Managed install lifecycle (`POST|DELETE /harnesses/:id/install`).
    const harnessInstallMatch = /^\/harnesses\/(?<harnessId>[^/]+)\/install$/u.exec(url.pathname);
    if (harnessInstallMatch !== null) {
      const hub = yield* ChatHub;
      const harnessId = decodeURIComponent(harnessInstallMatch.groups?.harnessId ?? "");
      if (request.method === "POST") {
        return jsonWithCors({
          harnesses: yield* hub.installHarness(harnessId),
        });
      }
      if (request.method === "DELETE") {
        return jsonWithCors({
          harnesses: yield* hub.uninstallHarness(harnessId),
        });
      }
      return errorResponse("method not allowed", 405);
    }

    // Verify one harness's launch path (`POST /harnesses/:id/verify`).
    const harnessVerifyMatch = /^\/harnesses\/(?<harnessId>[^/]+)\/verify$/u.exec(url.pathname);
    if (harnessVerifyMatch !== null && request.method === "POST") {
      const hub = yield* ChatHub;
      const result = yield* hub.verifyHarness(
        decodeURIComponent(harnessVerifyMatch.groups?.harnessId ?? ""),
      );
      return jsonWithCors({ result });
    }

    return null;
  });

/**
 * `#/settings` HTTP surface: Profile CRUD + the active Profile, per-harness
 * binary overrides, **Refresh Models** discovery, the harness catalog
 * (`GET /harnesses`), and registered provider lifecycle (registry search,
 * register/unregister, managed install, verify). Returns `null` when the
 * path belongs to another route.
 */
const handleSettingsRoutes = (
  request: HttpServerRequest.HttpServerRequest,
  url: URL,
): Effect.Effect<
  HttpServerResponse.HttpServerResponse | null,
  never,
  ChatHub | ChildProcessSpawner.ChildProcessSpawner
> =>
  Effect.gen(function* handleSettingsRoutes() {
    const providerResponse = yield* handleProviderRoutes(request, url);
    if (providerResponse !== null) {
      return providerResponse;
    }

    // **Refresh Models**: `initialize` + ephemeral `session/new` in a scratch
    // dir, cached in `harness_settings.catalog_json` and returned.
    const harnessDiscoverMatch = /^\/harnesses\/([^/]+)\/discover$/u.exec(url.pathname);
    if (harnessDiscoverMatch !== null && request.method === "POST") {
      const hub = yield* ChatHub;
      const harnessId = decodeURIComponent(harnessDiscoverMatch[1] ?? "");
      const configOptions = yield* hub.discoverHarness(harnessId);
      return HttpServerResponse.jsonUnsafe({
        configOptions,
        harnessId,
      }).pipe(HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"));
    }

    // User binary override: persisted in SQLite and pushed into the registry
    // so the next launch re-resolves candidates against it.
    const harnessBinaryPathMatch = /^\/harnesses\/([^/]+)\/binary-path$/u.exec(url.pathname);
    if (harnessBinaryPathMatch !== null && request.method === "PUT") {
      const hub = yield* ChatHub;
      const harnessId = decodeURIComponent(harnessBinaryPathMatch[1] ?? "");
      const body = yield* request.json.pipe(Effect.catch(() => Effect.succeed(undefined)));
      const rawPath = (body as { binaryPath?: unknown } | undefined)?.binaryPath;
      if (rawPath !== null && rawPath !== undefined && typeof rawPath !== "string") {
        return errorResponse("binaryPath must be a string or null", 400);
      }
      const binaryPath =
        typeof rawPath === "string" && rawPath.trim().length > 0 ? rawPath.trim() : null;
      const harnesses = yield* hub.setHarnessBinaryPath(harnessId, binaryPath);
      return HttpServerResponse.jsonUnsafe({ harnesses }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
      );
    }

    // Profiles + the active Profile (`#/settings` Profiles tab).
    if (url.pathname === "/settings/profiles") {
      const hub = yield* ChatHub;
      if (request.method === "GET") {
        return HttpServerResponse.jsonUnsafe(yield* hub.settingsProfiles()).pipe(
          HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
        );
      }
      if (request.method === "POST") {
        const body = yield* request.json.pipe(Effect.catch(() => Effect.succeed(undefined)));
        const input = parseProfileBody(body);
        if (input === null) {
          return errorResponse("a Profile needs a name and a role matrix", 400);
        }
        const profile = yield* hub.createProfile({
          name: input.name ?? "Profile",
          roles: input.roles ?? normalizeProfileRoles({}),
        });
        return HttpServerResponse.jsonUnsafe({ profile }, { status: 201 }).pipe(
          HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
        );
      }
    }

    const profileMatch = /^\/settings\/profiles\/([^/]+)$/u.exec(url.pathname);
    if (profileMatch !== null) {
      const hub = yield* ChatHub;
      const profileId = decodeURIComponent(profileMatch[1] ?? "");
      if (request.method === "PUT") {
        const body = yield* request.json.pipe(Effect.catch(() => Effect.succeed(undefined)));
        const input = parseProfileBody(body);
        if (input === null) {
          return errorResponse("nothing to update", 400);
        }
        const profile = yield* hub.updateProfile({
          profileId,
          ...(input.name === undefined ? {} : { name: input.name }),
          ...(input.roles === undefined ? {} : { roles: input.roles }),
        });
        if (profile === null) {
          return notFoundResponse(`unknown profile: ${profileId}`);
        }
        return HttpServerResponse.jsonUnsafe({ profile }).pipe(
          HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
        );
      }
      if (request.method === "DELETE") {
        const deleted = yield* hub.deleteProfile(profileId);
        if (!deleted) {
          return notFoundResponse(`unknown profile: ${profileId}`);
        }
        return HttpServerResponse.empty({ status: 204 }).pipe(
          HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
        );
      }
    }

    if (url.pathname === "/settings/active-profile" && request.method === "POST") {
      const hub = yield* ChatHub;
      const body = yield* request.json.pipe(Effect.catch(() => Effect.succeed(undefined)));
      const profileId = (body as { profileId?: unknown } | undefined)?.profileId;
      if (typeof profileId !== "string" || profileId.length === 0) {
        return errorResponse("profileId is required", 400);
      }
      const applied = yield* hub.setActiveProfile(profileId);
      if (!applied) {
        return notFoundResponse(`unknown profile: ${profileId}`);
      }
      return HttpServerResponse.jsonUnsafe(yield* hub.settingsProfiles()).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
      );
    }
    return null;
  });

const FILE_ROUTE_PATTERN = /^\/workspaces\/([^/]+)\/files\/(tree|search|content|diff)$/u;

/**
 * Base branch for `scope=branch` diffs: the Mission's own base branch, else
 * the project's default branch.
 */
const resolveBaseBranch = (
  historyStore: HistoryStore["Service"],
  workspaceId: string,
  projectId: string,
): Effect.Effect<string | null, HistoryError> =>
  Effect.gen(function* resolveBaseBranch() {
    const row = yield* historyStore.getWorkspaceRow(workspaceId);
    if (row?.baseBranch !== null && row?.baseBranch !== undefined) {
      return row.baseBranch;
    }
    const projects = yield* historyStore.listProjects();
    return projects.find((project) => project.id === projectId)?.defaultBranch ?? null;
  });

/**
 * Workspace-scoped file browsing for the **Files** inspector and File tabs:
 * `tree`, `search`, `content`, and `diff`. Every path is resolved with
 * `resolveContainedPath` so requests cannot read outside the workspace root.
 * Returns `null` for other routes.
 */
const handleFileRoutes = (
  request: HttpServerRequest.HttpServerRequest,
  url: URL,
): Effect.Effect<HttpServerResponse.HttpServerResponse | null, HistoryError, HistoryStore> =>
  Effect.gen(function* handleFileRoutes() {
    const match = FILE_ROUTE_PATTERN.exec(url.pathname);
    if (match === null || request.method !== "GET") {
      return null;
    }
    const workspaceId = decodeURIComponent(match[1] ?? "");
    const action = match[2] ?? "";
    const historyStore = yield* HistoryStore;
    const location = yield* historyStore.getWorkspaceLocation(workspaceId);
    if (location === null) {
      return notFoundResponse(`unknown workspace: ${workspaceId}`);
    }
    try {
      if (!fs.statSync(location.cwd).isDirectory()) {
        return notFoundResponse(`workspace folder missing: ${location.cwd}`);
      }
    } catch {
      return notFoundResponse(`workspace folder missing: ${location.cwd}`);
    }

    if (action === "tree") {
      const { tree } = readWorkspaceTree(location.cwd, workspaceId);
      return jsonWithCors({
        ...tree,
        root: location.cwd,
        workspaceId,
      });
    }

    if (action === "search") {
      return jsonWithCors(
        searchWorkspaceFiles(location.cwd, workspaceId, url.searchParams.get("q") ?? ""),
      );
    }

    const rawPath = url.searchParams.get("path");
    if (rawPath === null) {
      return errorResponse("path is required", 400);
    }
    const contained = resolveContainedPath(location.cwd, rawPath);
    if (!contained.ok) {
      return errorResponse(
        `path is not inside the workspace: ${rawPath}`,
        contained.reason === "invalid_path" ? 400 : 403,
      );
    }

    if (action === "content") {
      const content = readWorkspaceFileContent(contained.absolutePath, contained.relativePath);
      if (content === null) {
        return notFoundResponse(`unknown file: ${contained.relativePath}`);
      }
      return jsonWithCors(content);
    }

    const scopeParam = url.searchParams.get("scope") ?? "working";
    const scope = scopeParam === "branch" ? "branch" : "working";
    const baseBranch =
      scope === "branch"
        ? yield* resolveBaseBranch(historyStore, workspaceId, location.projectId)
        : null;
    return jsonWithCors(
      readWorkspaceFileDiff({
        baseBranch,
        relativePath: contained.relativePath,
        root: location.cwd,
        scope,
        workspaceId,
      }),
    );
  });

const CONTEXT_ROUTE_PATTERN = /^\/workspaces\/([^/]+)\/context$/u;

/**
 * How many canonical turns feed the Context pane's history and character
 * estimates. The chat itself pages further back on demand.
 */
const CONTEXT_HISTORY_TURN_LIMIT = 100;

/**
 * `GET /workspaces/:id/context`: everything the **Context** (**Standard
 * Memory**) pane renders — discovered instruction/config sources, the active
 * role brief, live ACP `availableCommands`, canonical SQLite history, and the
 * coalesced ACP `usage_update` split across those characters.
 */
const handleContextRoute = (
  request: HttpServerRequest.HttpServerRequest,
  url: URL,
): Effect.Effect<
  HttpServerResponse.HttpServerResponse | null,
  HistoryError,
  HistoryStore | ChatHub
> =>
  Effect.gen(function* handleContextRoute() {
    const match = CONTEXT_ROUTE_PATTERN.exec(url.pathname);
    if (match === null || request.method !== "GET") {
      return null;
    }
    const workspaceId = decodeURIComponent(match[1] ?? "");
    const historyStore = yield* HistoryStore;
    const location = yield* historyStore.getWorkspaceLocation(workspaceId);
    if (location === null) {
      return notFoundResponse(`unknown workspace: ${workspaceId}`);
    }
    const row = yield* historyStore.getWorkspaceRow(workspaceId);
    const turns = yield* historyStore.listTurns({
      limit: CONTEXT_HISTORY_TURN_LIMIT,
      workspaceId,
    });
    const hub = yield* ChatHub;
    const availableCommands = yield* hub.availableCommands(workspaceId);
    const usage = yield* hub.contextUsage(workspaceId);
    return jsonWithCors(
      buildWorkspaceContext({
        availableCommands,
        goal: row?.goal ?? null,
        kind: location.kind,
        name: row?.name ?? workspaceId,
        phase: row?.phase ?? "specify",
        root: location.cwd,
        specSummary: row?.specSummary ?? null,
        turns,
        usage,
        workspaceId,
      }),
    );
  });

export const handleHttpRequest = (
  options: ChatServerOptions,
): Effect.Effect<
  HttpServerResponse.HttpServerResponse,
  HistoryError | SocketError | HttpServerError,
  | HttpServerRequest.HttpServerRequest
  | Scope.Scope
  | ChatHub
  | HistoryStore
  | ChildProcessSpawner.ChildProcessSpawner
  | ScriptRunner
  | TerminalManager
> =>
  Effect.gen(function* handleHttpRequest() {
    const request = yield* HttpServerRequest.HttpServerRequest;
    if (request.method === "OPTIONS") {
      return HttpServerResponse.empty({ status: 204 }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
        HttpServerResponse.setHeader(
          "Access-Control-Allow-Methods",
          "GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS",
        ),
        HttpServerResponse.setHeader(
          "Access-Control-Allow-Headers",
          "Authorization, Content-Type, X-Sakti-Token, X-Sakti-Workspace-Id, X-Sakti-Tool-Exposure, Mcp-Session-Id, Mcp-Protocol-Version, Mcp-Name",
        ),
        HttpServerResponse.setHeader(
          "Access-Control-Expose-Headers",
          "Mcp-Session-Id, Mcp-Protocol-Version",
        ),
      );
    }
    const url = new URL(request.url, "http://localhost");

    // Streamable HTTP `/mcp`: harnesses authenticate with `x-sakti-token`
    // (Bearer also accepted) and scope every call with `x-sakti-workspace-id`,
    // so one endpoint serves Plan and Missions with strictly different tool
    // surfaces. `handleMcpHttpRequest` owns the HTTP policy (CORS, 401/400/403,
    // SSE on GET) and routes the frame to either `McpServer.layerHttp` or the
    // stateless JSON-RPC fallback.
    if (url.pathname === MCP_PATH) {
      const historyStore = yield* HistoryStore;
      const hub = yield* ChatHub;
      return yield* handleMcpHttpRequest({
        historyStore,
        missionTools: hub.missionTools,
        request,
        streamable: options.mcp?.current,
        token: options.token,
      });
    }

    if (!isAuthorized(request, options.token)) {
      return HttpServerResponse.jsonUnsafe({ error: "unauthorized" }, { status: 401 }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
      );
    }

    if (url.pathname === "/health") {
      return HttpServerResponse.jsonUnsafe({ ok: true });
    }

    // Registered harnesses + live availability/auth state so the desktop
    // composer can offer `vibe-acp` and Antigravity with capabilities
    // (`promptSteers`) and the `agy --login` recovery hint.
    if (url.pathname === "/harnesses" && request.method === "GET") {
      const hub = yield* ChatHub;
      const harnesses = yield* hub.harnessAvailability();
      return HttpServerResponse.jsonUnsafe({ harnesses }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
      );
    }

    // Profiles, app settings, per-harness settings, and model discovery all
    // live behind `#/settings`; handled in one place to keep this router flat.
    const settingsResponse = yield* handleSettingsRoutes(request, url);
    if (settingsResponse !== null) {
      return settingsResponse;
    }

    if (url.pathname === "/ws") {
      const hub = yield* ChatHub;
      const socket = yield* request.upgrade;
      yield* Effect.catchIf(
        hub.registerConnection(socket, chunkToCommand),
        () => true,
        () => Effect.void,
      );
      return HttpServerResponse.empty();
    }

    const turnsMatch = /^\/workspaces\/([^/]+)\/turns$/u.exec(url.pathname);
    if (turnsMatch !== null) {
      const historyStore = yield* HistoryStore;
      const query = parseHistoryQuery(url);
      const turns = yield* historyStore.listTurns({
        workspaceId: decodeURIComponent(turnsMatch[1] ?? ""),
        beforeSeq: query.beforeSeq,
        limit: query.limit,
      });
      return HttpServerResponse.jsonUnsafe({ turns }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
      );
    }

    const projectsMatch = url.pathname === "/projects";
    if (projectsMatch && request.method === "GET") {
      const historyStore = yield* HistoryStore;
      const projects = yield* historyStore.listProjects();
      return HttpServerResponse.jsonUnsafe({ projects }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
      );
    }
    if (projectsMatch && request.method === "POST") {
      const historyStore = yield* HistoryStore;
      const body = yield* request.json.pipe(Effect.catch(() => Effect.succeed(undefined)));
      const input = parseProjectBody(body);
      if (input === null) {
        return errorResponse("rootPath must be an existing absolute directory", 400);
      }
      // Registering the same folder twice returns the existing project.
      const existing = yield* historyStore.getProjectByRootPath(input.rootPath);
      if (existing !== null) {
        // Re-opening a project warms its `codedb` index in the background, so
        // the first Mission can be seeded from it without waiting.
        warmCodedbIndex(existing.rootPath);
        return HttpServerResponse.jsonUnsafe({ project: existing }).pipe(
          HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
        );
      }
      const project = yield* historyStore.createProject(input);
      // A fresh Plan workspace follows the active Profile's `plan` role.
      const hub = yield* ChatHub;
      yield* hub.applyPlanProfileDefaults(planWorkspaceId(project.id));
      // Warm the root index off the request path: never delays registration.
      warmCodedbIndex(project.rootPath);
      return HttpServerResponse.jsonUnsafe({ project }, { status: 201 }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
      );
    }

    const projectDeleteMatch = /^\/projects\/([^/]+)$/u.exec(url.pathname);
    if (projectDeleteMatch !== null && request.method === "DELETE") {
      const historyStore = yield* HistoryStore;
      const scriptRunner = yield* ScriptRunner;
      const terminalManager = yield* TerminalManager;
      const projectId = decodeURIComponent(projectDeleteMatch[1] ?? "");
      const workspaceIds = yield* historyStore.deleteProject(projectId);
      if (workspaceIds.length === 0) {
        return notFoundResponse(`unknown project: ${projectId}`);
      }
      // Teardown: no script child process or PTY survives its project.
      yield* Effect.forEach(
        workspaceIds,
        (workspaceId) =>
          Effect.all([
            scriptRunner.killWorkspace(workspaceId),
            terminalManager.killWorkspace(workspaceId),
          ]),
        {
          discard: true,
        },
      );
      return HttpServerResponse.empty({ status: 204 }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
      );
    }

    const onboardingMatch = /^\/workspaces\/([^/]+)\/onboarding$/u.exec(url.pathname);
    if (onboardingMatch !== null && request.method === "GET") {
      const historyStore = yield* HistoryStore;
      const workspaceId = decodeURIComponent(onboardingMatch[1] ?? "");
      const location = yield* historyStore.getWorkspaceLocation(workspaceId);
      if (location === null) {
        return notFoundResponse(`unknown workspace: ${workspaceId}`);
      }
      return HttpServerResponse.jsonUnsafe({
        ...inspectOnboarding(location.cwd),
        kind: location.kind,
        workspaceId,
      }).pipe(HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"));
    }

    // Workspace-scoped `tree` / `search` / `content` / `diff` for the Files
    // inspector and read-only File tabs.
    const fileResponse = yield* handleFileRoutes(request, url);
    if (fileResponse !== null) {
      return fileResponse;
    }

    // Context (**Standard Memory**): discovered instructions, role brief, live
    // ACP commands, canonical SQLite history, and the estimated usage split.
    const contextResponse = yield* handleContextRoute(request, url);
    if (contextResponse !== null) {
      return contextResponse;
    }

    const scriptsMatch = /^\/workspaces\/([^/]+)\/scripts$/u.exec(url.pathname);
    if (scriptsMatch !== null && request.method === "GET") {
      const scriptRunner = yield* ScriptRunner;
      const workspaceId = decodeURIComponent(scriptsMatch[1] ?? "");
      return yield* Effect.matchEffect(scriptRunner.listScripts(workspaceId), {
        onFailure: scriptErrorResponse,
        onSuccess: (dto) =>
          Effect.succeed(
            HttpServerResponse.jsonUnsafe(dto).pipe(
              HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
            ),
          ),
      });
    }

    const scriptActionMatch =
      /^\/workspaces\/([^/]+)\/scripts\/([^/]+)\/(start|stop|restart)$/u.exec(url.pathname);
    if (scriptActionMatch !== null && request.method === "POST") {
      const scriptRunner = yield* ScriptRunner;
      const workspaceId = decodeURIComponent(scriptActionMatch[1] ?? "");
      const scriptName = decodeURIComponent(scriptActionMatch[2] ?? "");
      const action = scriptActionMatch[3] ?? "start";
      const run = () =>
        action === "start"
          ? scriptRunner.start(workspaceId, scriptName)
          : action === "stop"
            ? scriptRunner.stop(workspaceId, scriptName)
            : scriptRunner.restart(workspaceId, scriptName);
      return yield* Effect.matchEffect(run(), {
        onFailure: scriptErrorResponse,
        onSuccess: (state) =>
          Effect.succeed(
            HttpServerResponse.jsonUnsafe({ script: state }).pipe(
              HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
            ),
          ),
      });
    }

    const terminalsListMatch = /^\/workspaces\/([^/]+)\/terminals$/u.exec(
      url.pathname,
    );
    if (terminalsListMatch !== null && request.method === "GET") {
      const terminalManager = yield* TerminalManager;
      const workspaceId = decodeURIComponent(terminalsListMatch[1] ?? "");
      return yield* Effect.matchEffect(
        terminalManager.listTerminals(workspaceId),
        {
          onFailure: terminalErrorResponse,
          onSuccess: (dto) =>
            Effect.succeed(
              HttpServerResponse.jsonUnsafe(dto).pipe(
                HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
              ),
            ),
        },
      );
    }

    if (terminalsListMatch !== null && request.method === "POST") {
      const terminalManager = yield* TerminalManager;
      const workspaceId = decodeURIComponent(terminalsListMatch[1] ?? "");
      const body = (yield* request.json.pipe(
        Effect.catch(() => Effect.succeed(undefined)),
      )) as {
        readonly name?: unknown;
        readonly cols?: unknown;
        readonly rows?: unknown;
      } | undefined;
      const name =
        typeof body?.name === "string" && body.name.trim().length > 0
          ? body.name.trim()
          : undefined;
      const cols = typeof body?.cols === "number" ? body.cols : undefined;
      const rows = typeof body?.rows === "number" ? body.rows : undefined;
      return yield* Effect.matchEffect(
        terminalManager.openTerminal({
          ...(cols !== undefined ? { cols } : {}),
          ...(name !== undefined ? { name } : {}),
          ...(rows !== undefined ? { rows } : {}),
          workspaceId,
        }),
        {
          onFailure: terminalErrorResponse,
          onSuccess: (terminal) =>
            Effect.succeed(
              HttpServerResponse.jsonUnsafe({ terminal }, { status: 201 }).pipe(
                HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
              ),
            ),
        },
      );
    }

    const terminalDeleteMatch = /^\/terminals\/([^/]+)$/u.exec(url.pathname);
    if (terminalDeleteMatch !== null && request.method === "DELETE") {
      const terminalManager = yield* TerminalManager;
      const terminalId = decodeURIComponent(terminalDeleteMatch[1] ?? "");
      return yield* Effect.matchEffect(
        terminalManager.killTerminal(terminalId),
        {
          onFailure: terminalErrorResponse,
          onSuccess: () =>
            Effect.succeed(
              HttpServerResponse.jsonUnsafe({ deleted: true, terminalId }).pipe(
                HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
              ),
            ),
        },
      );
    }

    const missionActionMatch =
      /^\/workspaces\/([^/]+)\/(approve-mission|dismiss-mission|approve-build|complete-merge|mark-done|start-onboarding|archive)$/u.exec(
        url.pathname,
      );
    if (missionActionMatch !== null && request.method === "POST") {
      const hub = yield* ChatHub;
      const workspaceId = decodeURIComponent(missionActionMatch[1] ?? "");
      const route = MISSION_ACTION_ROUTES[missionActionMatch[2] ?? ""];
      if (route === undefined) {
        return notFoundResponse(`unknown mission action: ${url.pathname}`);
      }
      const body =
        route.action === "approve_build" ||
        route.action === "approve_mission" ||
        route.action === "mark_done"
          ? yield* request.json.pipe(Effect.catch(() => Effect.succeed(null)))
          : null;
      const parsedMode: ApproveBuildModeInput =
        route.action === "approve_build" ? parseApproveBuildMode(body) : { kind: "default" };
      if (parsedMode.kind === "invalid") {
        return jsonWithCors(
          {
            error: {
              code: "invalid_input",
              message: `unknown build execution mode: ${parsedMode.raw} (use "seq", "dag", or "max")`,
            },
          },
          400,
        );
      }
      const mode = parsedMode.kind === "valid" ? parsedMode.mode : undefined;
      const baseBranch =
        route.action === "approve_mission" ? parseApproveMissionBaseBranch(body) : undefined;
      const markDoneBody =
        route.action === "mark_done" && typeof body === "object" && body !== null
          ? (body as { readonly commit?: unknown; readonly commitMessage?: unknown })
          : undefined;
      const commit =
        typeof markDoneBody?.commit === "boolean" ? markDoneBody.commit : undefined;
      const commitMessage =
        typeof markDoneBody?.commitMessage === "string" &&
        markDoneBody.commitMessage.trim().length > 0
          ? markDoneBody.commitMessage.trim()
          : undefined;
      return yield* Effect.matchEffect(
        hub.missionAction(workspaceId, route.action, {
          ...(mode === undefined ? {} : { mode }),
          ...(baseBranch === undefined ? {} : { baseBranch }),
          ...(commit === undefined ? {} : { commit }),
          ...(commitMessage === undefined ? {} : { commitMessage }),
        }),
        {
          onFailure: (error: MissionError) =>
            Effect.succeed(
              HttpServerResponse.jsonUnsafe(
                {
                  error: { code: error.code, message: error.message },
                },
                { status: missionErrorStatus(error) },
              ).pipe(HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*")),
            ),
          onSuccess: (outcome) =>
            Effect.succeed(
              HttpServerResponse.jsonUnsafe({
                conflict: outcome.conflict ?? null,
                mission: outcome.mission,
              }).pipe(HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*")),
            ),
        },
      );
    }

    const branchesMatch = /^\/workspaces\/([^/]+)\/branches$/u.exec(url.pathname);
    if (branchesMatch !== null && request.method === "GET") {
      const historyStore = yield* HistoryStore;
      const workspaceId = decodeURIComponent(branchesMatch[1] ?? "");
      const location = yield* historyStore.getWorkspaceLocation(workspaceId);
      if (location === null) {
        return notFoundResponse(`unknown workspace: ${workspaceId}`);
      }
      return HttpServerResponse.jsonUnsafe({
        branches: listLocalBranches(location.cwd),
        currentBranch: resolveCurrentBranch(location.cwd),
      }).pipe(HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"));
    }

    const specFilesMatch = /^\/workspaces\/([^/]+)\/spec-files$/u.exec(url.pathname);
    if (specFilesMatch !== null && request.method === "GET") {
      const historyStore = yield* HistoryStore;
      const workspaceId = decodeURIComponent(specFilesMatch[1] ?? "");
      const location = yield* historyStore.getWorkspaceLocation(workspaceId);
      if (location === null) {
        return notFoundResponse(`unknown workspace: ${workspaceId}`);
      }
      const missionSlug = missionSlugFromId(workspaceId);
      return HttpServerResponse.jsonUnsafe({
        dir: missionSpecDirRelative(missionSlug),
        files: listMissionSpecFiles(location.cwd, missionSlug),
      }).pipe(HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"));
    }

    const missionReadMatch = /^\/workspaces\/([^/]+)\/mission$/u.exec(url.pathname);
    if (missionReadMatch !== null && request.method === "GET") {
      const hub = yield* ChatHub;
      const workspaceId = decodeURIComponent(missionReadMatch[1] ?? "");
      const mission = yield* hub.getMissionRow(workspaceId);
      if (mission === null) {
        return notFoundResponse(`unknown workspace: ${workspaceId}`);
      }
      return HttpServerResponse.jsonUnsafe({ mission }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
      );
    }

    return HttpServerResponse.text("not found", { status: 404 }).pipe(
      HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
    );
  });

export const nodeHttpServerLayer: Layer.Layer<HttpServer.HttpServer, ServeError> =
  NodeHttpServer.layer(() => http.createServer(), {
    port: 0,
    host: "127.0.0.1",
  });
