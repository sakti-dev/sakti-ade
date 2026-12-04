import * as NodeHttpServer from "@effect/platform-node/NodeHttpServer";
import { Effect, Layer, Scope } from "effect";
import { HttpServer, HttpServerRequest, HttpServerResponse } from "effect/http";
import type { SocketError } from "effect/socket/Socket";
import type { HttpServerError, ServeError } from "effect/http/HttpServerError";
import http from "node:http";
import { randomUUID } from "node:crypto";

import { HistoryError, HistoryStore } from "../history/history-store.ts";
import type { ChildProcessSpawner } from "effect/process";
import { ChatHub } from "../hub/chat-hub.ts";
import type { ClientCommand } from "../protocol.ts";
import { isClientCommand } from "../protocol.ts";

const textDecoder = new TextDecoder();

export interface ChatServerOptions {
  readonly token: string;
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
> =>
  Effect.gen(function* () {
    const request = yield* HttpServerRequest.HttpServerRequest;
    if (request.method === "OPTIONS") {
      return HttpServerResponse.empty({ status: 204 }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
        HttpServerResponse.setHeader("Access-Control-Allow-Headers", "Authorization, Content-Type"),
      );
    }
    if (!isAuthorized(request, options.token)) {
      return HttpServerResponse.jsonUnsafe({ error: "unauthorized" }, { status: 401 }).pipe(
        HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
      );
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

    return HttpServerResponse.text("not found", { status: 404 }).pipe(
      HttpServerResponse.setHeader("Access-Control-Allow-Origin", "*"),
    );
  });

export const nodeHttpServerLayer: Layer.Layer<HttpServer.HttpServer, ServeError> =
  NodeHttpServer.layer(() => http.createServer(), {
    port: 0,
    host: "127.0.0.1",
  });
