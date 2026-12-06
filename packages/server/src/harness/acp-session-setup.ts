import { Effect } from "effect";

import type { ConfigOptionDto } from "../protocol.ts";
import { extractConfigOptions } from "./acp-config-options.ts";
import type { InstructionsDelivery, ResumePreference } from "./acp-dialect.ts";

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
  /** `session/load` (vibe-acp) vs `session/resume` (agy) reattach. */
  readonly resumePreference?: ResumePreference | undefined;
  /**
   * Standing instructions for a freshly created session. Delivered through
   * `session/new._meta.antigravity.systemPrompt.append` when the dialect uses
   * `meta-append`; `first-turn-prefix` dialects frame the first prompt instead.
   */
  readonly instructions?: string | undefined;
  readonly instructionsDelivery?: InstructionsDelivery | undefined;
  /** Dialect `initialize.clientCapabilities` (e.g. `elicitation` forms). */
  readonly clientCapabilities?: Readonly<Record<string, unknown>> | undefined;
  /** Dialect session-loss predicate, used to mark a poisoned session. */
  readonly sessionLost?: ((message: string) => boolean) | undefined;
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
 * Picks the restore method the dialect prefers, falling back to whatever the
 * agent advertises. `vibe-acp` prefers `session/load` (it replays history),
 * Antigravity prefers `session/resume` (reattach without replay).
 */
const selectRestoreMethod = (input: {
  readonly preference: ResumePreference;
  readonly supportsLoad: boolean;
  readonly supportsResume: boolean;
}): "session/load" | "session/resume" | undefined => {
  const load = input.supportsLoad ? ("session/load" as const) : undefined;
  const resume = input.supportsResume ? ("session/resume" as const) : undefined;
  return input.preference === "resume" ? (resume ?? load) : (load ?? resume);
};

/**
 * `session/new._meta` carrying standing instructions for `meta-append`
 * dialects (`_meta.antigravity.systemPrompt.append`).
 */
const instructionsMeta = <E>(
  options: AcpSetupOptions<E>
):
  | {
      readonly antigravity: {
        readonly systemPrompt: { readonly append: string };
      };
    }
  | undefined => {
  const instructions = options.instructions?.trim() ?? "";
  if (
    options.instructionsDelivery !== "meta-append" ||
    instructions.length === 0
  ) {
    return undefined;
  }
  return { antigravity: { systemPrompt: { append: instructions } } };
};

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
      ...(options.clientCapabilities === undefined
        ? {}
        : { clientCapabilities: options.clientCapabilities }),
    });
    const init = (initRaw ?? {}) as AcpInitializeResult;
    const caps = init.agentCapabilities;
    const supportsLoad = caps?.loadSession === true;
    const supportsResume = caps?.sessionCapabilities?.resume != null;
    const supportsList = caps?.sessionCapabilities?.list != null;

    let restoreError: string | undefined;
    if (options.savedSessionId) {
      const method = selectRestoreMethod({
        preference: options.resumePreference ?? "load",
        supportsLoad,
        supportsResume,
      });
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
        restoreError =
          options.sessionLost?.(opened.reason) === true
            ? `session lost: ${opened.reason}`
            : opened.reason;
      } else {
        restoreError = "agent does not advertise loadSession or session.resume";
      }
    }

    const sessionResult = yield* options.request("session/new", {
      cwd: options.cwd,
      mcpServers: [...mcpServers],
      ...(instructionsMeta(options) === undefined
        ? {}
        : { _meta: instructionsMeta(options) }),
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
