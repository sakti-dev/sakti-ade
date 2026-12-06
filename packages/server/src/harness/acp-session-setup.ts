import { Effect } from "effect";

import type { ConfigOptionDto } from "../protocol.ts";
import { extractConfigOptions } from "./acp-config-options.ts";

export type AcpSessionStarted =
  | {
      readonly kind: "load";
      readonly sessionId: string;
      readonly cwd: string;
      readonly configOptions: readonly ConfigOptionDto[];
    }
  | {
      readonly kind: "resume";
      readonly sessionId: string;
      readonly cwd: string;
      readonly configOptions: readonly ConfigOptionDto[];
    }
  | {
      readonly kind: "new";
      readonly sessionId: string;
      readonly cwd: string;
      readonly replacedPreviousSession: boolean;
      readonly restoreError?: string | undefined;
      readonly configOptions: readonly ConfigOptionDto[];
    };

export interface AcpInitializeResult {
  readonly agentCapabilities?: {
    readonly loadSession?: boolean;
    readonly sessionCapabilities?: {
      readonly list?: unknown;
      readonly resume?: unknown;
    };
  };
}

/**
 * One MCP server the harness should connect to for this session. Sakti passes
 * its own Streamable HTTP `/mcp` endpoint so Plan can delegate Missions and a
 * Mission can report its own lifecycle transitions.
 */
export interface AcpMcpServer {
  readonly type: "http";
  readonly name: string;
  readonly url: string;
  readonly headers: readonly {
    readonly name: string;
    readonly value: string;
  }[];
}

export interface AcpSetupOptions<E> {
  readonly cwd: string;
  readonly savedSessionId?: string | null | undefined;
  /** MCP servers advertised on `session/new` / restored sessions. */
  readonly mcpServers?: readonly AcpMcpServer[] | undefined;
  readonly request: (
    method: string,
    params: unknown
  ) => Effect.Effect<unknown, E>;
  readonly errorMessage: (error: E) => string;
  readonly onAttachChange?: ((attaching: boolean) => void) | undefined;
}

const MAX_SESSION_LIST_PAGES = 5;

const findListedSessionCwd = <E>(
  request: AcpSetupOptions<E>["request"],
  sessionId: string
): Effect.Effect<string | undefined, never> =>
  Effect.gen(function* () {
    let cursor: string | undefined;
    for (let page = 0; page < MAX_SESSION_LIST_PAGES; page += 1) {
      const listed = yield* request(
        "session/list",
        cursor ? { cursor } : {}
      ).pipe(Effect.option);
      if (listed._tag === "None") {
        return undefined;
      }
      const value = listed.value as {
        readonly sessions?: readonly {
          readonly sessionId?: unknown;
          readonly cwd?: unknown;
        }[];
        readonly nextCursor?: unknown;
      };
      const match = value.sessions?.find(
        (s) => s.sessionId === sessionId && typeof s.cwd === "string"
      );
      if (match && typeof match.cwd === "string") {
        return match.cwd;
      }
      if (
        typeof value.nextCursor !== "string" ||
        value.nextCursor.length === 0
      ) {
        return undefined;
      }
      cursor = value.nextCursor;
    }
    return undefined;
  });

const tryOpenSavedSession = <E>(options: {
  readonly method: "session/load" | "session/resume";
  readonly sessionId: string;
  readonly cwd: string;
  readonly supportsList: boolean;
  readonly mcpServers: readonly AcpMcpServer[];
  readonly request: AcpSetupOptions<E>["request"];
  readonly errorMessage: AcpSetupOptions<E>["errorMessage"];
  readonly onAttachChange?: ((attaching: boolean) => void) | undefined;
}): Effect.Effect<
  | {
      readonly ok: true;
      readonly cwd: string;
      readonly configOptions: readonly ConfigOptionDto[];
    }
  | { readonly ok: false; readonly reason: string },
  never
> =>
  Effect.gen(function* () {
    const attemptLoad = (
      targetCwd: string
    ): Effect.Effect<
      | {
          readonly ok: true;
          readonly cwd: string;
          readonly configOptions: readonly ConfigOptionDto[];
        }
      | { readonly ok: false; readonly error: E },
      never
    > =>
      Effect.sync(() => {
        options.onAttachChange?.(true);
      }).pipe(
        Effect.andThen(
          options
            .request(options.method, {
              sessionId: options.sessionId,
              cwd: targetCwd,
              mcpServers: [...options.mcpServers],
            })
            .pipe(
              Effect.match({
                onFailure: (error) => ({ ok: false as const, error }),
                onSuccess: (result) => ({
                  ok: true as const,
                  cwd: targetCwd,
                  configOptions: extractConfigOptions(result),
                }),
              })
            )
        ),
        Effect.ensuring(
          Effect.sync(() => {
            options.onAttachChange?.(false);
          })
        )
      );

    const first = yield* attemptLoad(options.cwd);
    if (first.ok) {
      return first;
    }

    if (options.supportsList) {
      const listedCwd = yield* findListedSessionCwd(
        options.request,
        options.sessionId
      );
      if (listedCwd !== undefined && listedCwd !== options.cwd) {
        const retried = yield* attemptLoad(listedCwd);
        if (retried.ok) {
          return retried;
        }
        return { ok: false, reason: options.errorMessage(retried.error) };
      }
    }

    return { ok: false, reason: options.errorMessage(first.error) };
  });

/**
 * Orca-aligned ACP session open handshake:
 * 1. `initialize` to inspect capabilities (`loadSession`, `sessionCapabilities`).
 * 2. When `savedSessionId` is present and supported, try `session/load`
 *    (with `session/list` cwd lookup fallback) while suppressing replayed
 *    `session/update` notifications via `onAttachChange`.
 * 3. Otherwise (or on reopen failure), fall back cleanly to `session/new`
 *    so the caller can inject a compact SQLite handoff.
 */
export const setupAcpSession = <E>(
  options: AcpSetupOptions<E>
): Effect.Effect<AcpSessionStarted, E> =>
  Effect.gen(function* () {
    const mcpServers = options.mcpServers ?? [];
    const initRaw = yield* options.request("initialize", {
      protocolVersion: 1,
      clientInfo: { name: "sakti-code", version: "0.1.0" },
    });
    const init = (initRaw ?? {}) as AcpInitializeResult;
    const caps = init.agentCapabilities;
    const supportsLoad = caps?.loadSession === true;
    const supportsResume = caps?.sessionCapabilities?.resume != null;
    const supportsList = caps?.sessionCapabilities?.list != null;

    let restoreError: string | undefined;
    if (options.savedSessionId) {
      const method = supportsLoad
        ? "session/load"
        : supportsResume
          ? "session/resume"
          : undefined;
      if (method !== undefined) {
        const opened = yield* tryOpenSavedSession({
          method,
          sessionId: options.savedSessionId,
          cwd: options.cwd,
          mcpServers,
          supportsList,
          request: options.request,
          errorMessage: options.errorMessage,
          onAttachChange: options.onAttachChange,
        });
        if (opened.ok) {
          return {
            kind: method === "session/load" ? "load" : "resume",
            sessionId: options.savedSessionId,
            cwd: opened.cwd,
            configOptions: opened.configOptions,
          };
        }
        restoreError = opened.reason;
      } else {
        restoreError = "agent does not advertise loadSession or session.resume";
      }
    }

    const sessionResult = yield* options.request("session/new", {
      cwd: options.cwd,
      mcpServers: [...mcpServers],
    });
    const sessionIdValue = (
      sessionResult as { sessionId?: unknown } | undefined
    )?.sessionId;
    const sessionId =
      typeof sessionIdValue === "string" && sessionIdValue.length > 0
        ? sessionIdValue
        : "mock-session-1";

    return {
      kind: "new",
      sessionId,
      cwd: options.cwd,
      replacedPreviousSession: Boolean(options.savedSessionId),
      configOptions: extractConfigOptions(sessionResult),
      ...(restoreError !== undefined ? { restoreError } : {}),
    };
  });
