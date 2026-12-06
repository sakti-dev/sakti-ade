import { randomUUID } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";

import * as NodeHttpServer from "@effect/platform-node/NodeHttpServer";
import { Effect, Layer, Scope } from "effect";
import { HttpServer, HttpServerRequest, HttpServerResponse } from "effect/http";
import type { HttpServerError, ServeError } from "effect/http/HttpServerError";
import type { ChildProcessSpawner } from "effect/process";
import type { SocketError } from "effect/socket/Socket";

import { HistoryError, HistoryStore } from "../history/history-store.ts";
import { ChatHub } from "../hub/chat-hub.ts";
import type { ClientCommand } from "../protocol.ts";
import { isClientCommand } from "../protocol.ts";
import { ScriptRunner, ScriptRunnerError } from "../scripts/script-runner.ts";
import { inspectOnboarding } from "../workspace/onboarding.ts";

const textDecoder = new TextDecoder();

export interface ChatServerOptions {
  readonly token: string;
}

export const makeToken = (): string => randomUUID();

const readToken = (requestUrl: string): string | undefined => {
  const url = new URL(requestUrl, "http://localhost");
  return url.searchParams.get("token") ?? undefined;
};

const isAuthorized = (
  request: HttpServerRequest.HttpServerRequest,
  token: string
): boolean =>
  readToken(request.url) === token ||
  request.headers["authorization"] === `Bearer ${token}`;

const chunkToCommand = (
  chunk: string | Uint8Array
): ClientCommand | undefined => {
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

const notFoundResponse = (
  message: string
): HttpServerResponse.HttpServerResponse =>
  HttpServerResponse.jsonUnsafe({ error: message }, { status: 404 }).pipe(
    HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*")
  );

const errorResponse = (
  message: string,
  status: number
): HttpServerResponse.HttpServerResponse =>
  HttpServerResponse.jsonUnsafe({ error: message }, { status }).pipe(
    HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*")
  );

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
  body: unknown
): {
  readonly rootPath: string;
  readonly name?: string;
  readonly defaultBranch?: string | null;
} | null => {
  if (typeof body !== "object" || body === null) {
    return null;
  }
  const rootPath = validateProjectRoot(
    (body as { rootPath?: unknown }).rootPath
  );
  if (rootPath === null) {
    return null;
  }
  const rawName = (body as { name?: unknown }).name;
  const rawBranch = (body as { defaultBranch?: unknown }).defaultBranch;
  return {
    ...(typeof rawName === "string" && rawName.trim().length > 0
      ? { name: rawName.trim() }
      : {}),
    ...(typeof rawBranch === "string" && rawBranch.trim().length > 0
      ? { defaultBranch: rawBranch.trim() }
      : rawBranch === null
        ? { defaultBranch: null }
        : {}),
    rootPath,
  };
};

const scriptRunnerErrorStatus = (
  error: ScriptRunnerError | HistoryError
): number => {
  if (error instanceof ScriptRunnerError) {
    return error.code === "unknown_workspace" || error.code === "unknown_script"
      ? 404
      : 500;
  }
  return 500;
};

const scriptErrorResponse = (
  error: ScriptRunnerError | HistoryError
): Effect.Effect<HttpServerResponse.HttpServerResponse> =>
  Effect.succeed(
    scriptRunnerErrorStatus(error) === 404
      ? notFoundResponse(error.message)
      : errorResponse(error.message, 500)
  );

const parseHistoryQuery = (
  url: URL
): { readonly beforeSeq: number | undefined; readonly limit: number } => {
  const beforeSeqRaw = url.searchParams.get("beforeSeq");
  const limitRaw = url.searchParams.get("limit");
  const beforeSeq = beforeSeqRaw === null ? undefined : Number(beforeSeqRaw);
  const limit = limitRaw === null ? DEFAULT_HISTORY_LIMIT : Number(limitRaw);
  return {
    beforeSeq:
      beforeSeq !== undefined && Number.isFinite(beforeSeq)
        ? beforeSeq
        : undefined,
    limit: Number.isFinite(limit)
      ? Math.min(Math.max(Math.trunc(limit), 1), 200)
      : DEFAULT_HISTORY_LIMIT,
  };
};

export const handleHttpRequest = (
  options: ChatServerOptions
): Effect.Effect<
  HttpServerResponse.HttpServerResponse,
  HistoryError | SocketError | HttpServerError,
  | HttpServerRequest.HttpServerRequest
  | Scope.Scope
  | ChatHub
  | HistoryStore
  | ChildProcessSpawner.ChildProcessSpawner
  | ScriptRunner
> =>
  Effect.gen(function* () {
    const request = yield* HttpServerRequest.HttpServerRequest;
    if (request.method === "OPTIONS") {
      return HttpServerResponse.empty({ status: 204 }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
        HttpServerResponse.setHeader(
          "Access-Control-Allow-Headers",
          "Authorization, Content-Type"
        )
      );
    }
    if (!isAuthorized(request, options.token)) {
      return HttpServerResponse.jsonUnsafe(
        { error: "unauthorized" },
        { status: 401 }
      ).pipe(HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"));
    }
    const url = new URL(request.url, "http://localhost");

    if (url.pathname === "/health") {
      return HttpServerResponse.jsonUnsafe({ ok: true });
    }

    if (url.pathname === "/ws") {
      const hub = yield* ChatHub;
      const socket = yield* request.upgrade;
      yield* Effect.catchIf(
        hub.registerConnection(socket, chunkToCommand),
        () => true,
        () => Effect.void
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
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*")
      );
    }

    const projectsMatch = url.pathname === "/projects";
    if (projectsMatch && request.method === "GET") {
      const historyStore = yield* HistoryStore;
      const projects = yield* historyStore.listProjects();
      return HttpServerResponse.jsonUnsafe({ projects }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*")
      );
    }
    if (projectsMatch && request.method === "POST") {
      const historyStore = yield* HistoryStore;
      const body = yield* request.json.pipe(
        Effect.catch(() => Effect.succeed(undefined))
      );
      const input = parseProjectBody(body);
      if (input === null) {
        return errorResponse(
          "rootPath must be an existing absolute directory",
          400
        );
      }
      // Registering the same folder twice returns the existing project.
      const existing = yield* historyStore.getProjectByRootPath(input.rootPath);
      if (existing !== null) {
        return HttpServerResponse.jsonUnsafe({ project: existing }).pipe(
          HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*")
        );
      }
      const project = yield* historyStore.createProject(input);
      return HttpServerResponse.jsonUnsafe({ project }, { status: 201 }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*")
      );
    }

    const projectDeleteMatch = /^\/projects\/([^/]+)$/u.exec(url.pathname);
    if (projectDeleteMatch !== null && request.method === "DELETE") {
      const historyStore = yield* HistoryStore;
      const scriptRunner = yield* ScriptRunner;
      const projectId = decodeURIComponent(projectDeleteMatch[1] ?? "");
      const workspaceIds = yield* historyStore.deleteProject(projectId);
      if (workspaceIds.length === 0) {
        return notFoundResponse(`unknown project: ${projectId}`);
      }
      // Teardown: no script child process survives its project.
      yield* Effect.forEach(
        workspaceIds,
        (workspaceId) => scriptRunner.killWorkspace(workspaceId),
        {
          discard: true,
        }
      );
      return HttpServerResponse.empty({ status: 204 }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*")
      );
    }

    const onboardingMatch = /^\/workspaces\/([^/]+)\/onboarding$/u.exec(
      url.pathname
    );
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

    const scriptsMatch = /^\/workspaces\/([^/]+)\/scripts$/u.exec(url.pathname);
    if (scriptsMatch !== null && request.method === "GET") {
      const scriptRunner = yield* ScriptRunner;
      const workspaceId = decodeURIComponent(scriptsMatch[1] ?? "");
      return yield* Effect.matchEffect(scriptRunner.listScripts(workspaceId), {
        onFailure: scriptErrorResponse,
        onSuccess: (dto) =>
          Effect.succeed(
            HttpServerResponse.jsonUnsafe(dto).pipe(
              HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*")
            )
          ),
      });
    }

    const scriptActionMatch =
      /^\/workspaces\/([^/]+)\/scripts\/([^/]+)\/(start|stop|restart)$/u.exec(
        url.pathname
      );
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
              HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*")
            )
          ),
      });
    }

    return HttpServerResponse.text("not found", { status: 404 }).pipe(
      HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*")
    );
  });

export const nodeHttpServerLayer: Layer.Layer<
  HttpServer.HttpServer,
  ServeError
> = NodeHttpServer.layer(() => http.createServer(), {
  port: 0,
  host: "127.0.0.1",
});
