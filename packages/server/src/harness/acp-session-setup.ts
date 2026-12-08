import { Duration, Effect, Exit, Fiber, Scope } from "effect";

import type { ConfigOptionDto } from "../protocol.ts";
import { extractConfigOptions } from "./acp-config-options.ts";
import type { InstructionsDelivery, ResumePreference } from "./acp-dialect.ts";

/** Default bound for each handshake RPC (`initialize`, `session/new`, ...). */
export const DEFAULT_STARTUP_TIMEOUT_MS = 30_000;
/**
 * Default replay-idle gap for `session/load`: once replayed `session/update`
 * traffic starts, this much silence means the harness is ready provisionally.
 */
export const DEFAULT_SESSION_LOAD_REPLAY_IDLE_GAP_MS = 2_000;

const REPLAY_IDLE_POLL_MS = 25;

/**
 * Shared mutable signal for `session/load` replay activity: the connection
 * notes every `session/update` that arrives while a reattach is in progress,
 * and the replay-idle race reads the last activity timestamp.
 */
export interface AcpReplayIdleTracker {
  readonly noteReplayActivity: () => void;
  readonly reset: () => void;
  readonly lastReplayActivityAt: () => number | undefined;
}

export const makeAcpReplayIdleTracker = (): AcpReplayIdleTracker => {
  let lastReplayActivityAt: number | undefined;
  return {
    noteReplayActivity: () => {
      lastReplayActivityAt = Date.now();
    },
    reset: () => {
      lastReplayActivityAt = undefined;
    },
    lastReplayActivityAt: () => lastReplayActivityAt,
  };
};

export type AcpSessionStarted =
  | {
      readonly kind: "load";
      readonly sessionId: string;
      readonly cwd: string;
      readonly configOptions: readonly ConfigOptionDto[];
      /**
       * True when the harness advertises `loadSession` or
       * `sessionCapabilities.resume`: a respawned subprocess can reattach to
       * `sessionId` natively, so the idle reaper can use the short TTL.
       */
      readonly supportsNativeRestore: boolean;
    }
  | {
      readonly kind: "resume";
      readonly sessionId: string;
      readonly cwd: string;
      readonly configOptions: readonly ConfigOptionDto[];
      /** See the `load` variant. */
      readonly supportsNativeRestore: boolean;
    }
  | {
      readonly kind: "new";
      readonly sessionId: string;
      readonly cwd: string;
      readonly replacedPreviousSession: boolean;
      readonly restoreError?: string | undefined;
      readonly configOptions: readonly ConfigOptionDto[];
      /** See the `load` variant. */
      readonly supportsNativeRestore: boolean;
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
  /**
   * Bound (ms) for each handshake RPC (`initialize`, `session/new`,
   * `session/resume`, `session/load`); defaults to `DEFAULT_STARTUP_TIMEOUT_MS`.
   */
  readonly startupTimeoutMs?: number | undefined;
  /**
   * Builds the error a handshake RPC fails with when `startupTimeoutMs`
   * elapses. When omitted, no timeout is applied.
   */
  readonly timeoutError?: ((message: string) => E) | undefined;
  /**
   * Replay-idle gap (ms) for `session/load`; defaults to
   * `DEFAULT_SESSION_LOAD_REPLAY_IDLE_GAP_MS`.
   */
  readonly sessionLoadReplayIdleGapMs?: number | undefined;
  /**
   * Replay activity signal, fed by the connection while a reattach is in
   * progress. When provided (with `loadScope`), `session/load` races the RPC
   * response against a replay-idle gap — see `runLoadSessionWithReplayIdle`.
   */
  readonly replayTracker?: AcpReplayIdleTracker | undefined;
  /**
   * Scope owning the connection: the real `session/load` response fiber and
   * the late-config adoption fiber are forked into it, so closing the
   * connection (recycle/shutdown) cancels them cleanly.
   */
  readonly loadScope?: Scope.Scope | undefined;
  /**
   * Invoked when the real `session/load` response arrives after a provisional
   * replay-idle win and carries `configOptions`.
   */
  readonly onLateConfigOptions?:
    | ((configOptions: readonly ConfigOptionDto[]) => Effect.Effect<void>)
    | undefined;
  /**
   * Downgrades a harness `mode` that suppresses
   * `session/request_permission` to the harness's own accept-edits choice on
   * open, so the server-side phase and `codedb` guards stay enforceable. A
   * workspace whose user explicitly chose bypass passes `false`; omitting it
   * keeps the current behaviour of trusting the harness default.
   */
  readonly downgradeBypassMode?: boolean | undefined;
}

const MAX_SESSION_LIST_PAGES = 5;

/** Harness `mode` values that let an agent skip permission frames entirely. */
const BYPASS_MODE_VALUES: ReadonlySet<string> = new Set([
  "auto",
  "bypass",
  "bypass_permissions",
  "bypasspermissions",
  "full_access",
  "full-access",
  "fullaccess",
  "yolo",
]);

/** Harness `mode` values that still emit `session/request_permission`. */
const SAFE_MODE_VALUES: readonly string[] = [
  "accept_edits",
  "accept-edits",
  "acceptedits",
];

/**
 * Switches a bypass `mode` config option to the harness's accept-edits choice
 * and returns the config options the session ends up with. Best effort: a
 * harness that rejects `session/set_config_option` keeps its own options, and
 * a failure never fails the handshake.
 */
const preferSafePermissionMode = <E>(
  options: AcpSetupOptions<E>,
  sessionId: string,
  configOptions: readonly ConfigOptionDto[]
): Effect.Effect<readonly ConfigOptionDto[]> => {
  if (options.downgradeBypassMode !== true || configOptions.length === 0) {
    return Effect.succeed(configOptions);
  }
  const modeOption = configOptions.find((option) => option.id === "mode");
  const current = modeOption?.currentValue?.trim().toLowerCase();
  if (
    modeOption === undefined ||
    current === undefined ||
    !BYPASS_MODE_VALUES.has(current)
  ) {
    return Effect.succeed(configOptions);
  }
  const safeValue = modeOption.options
    .map((choice) => choice.value)
    .find((value) => SAFE_MODE_VALUES.includes(value.trim().toLowerCase()));
  if (safeValue === undefined) {
    return Effect.succeed(configOptions);
  }
  return withStartupTimeout(
    options,
    "session/set_config_option",
    options.request("session/set_config_option", {
      configId: modeOption.id,
      sessionId,
      value: safeValue,
    })
  ).pipe(
    Effect.match({
      onFailure: () => configOptions,
      onSuccess: (result) => {
        const updated = extractConfigOptions(result);
        return updated.length > 0 ? updated : configOptions;
      },
    })
  );
};

/**
 * Wraps one handshake RPC with the configurable startup timeout, producing
 * the caller-supplied error type when the bound elapses.
 */
const withStartupTimeout = <E>(
  options: AcpSetupOptions<E>,
  method: string,
  effect: Effect.Effect<unknown, E>
): Effect.Effect<unknown, E> => {
  const timeoutError = options.timeoutError;
  if (timeoutError === undefined) {
    return effect;
  }
  const timeoutMs = options.startupTimeoutMs ?? DEFAULT_STARTUP_TIMEOUT_MS;
  return effect.pipe(
    Effect.timeoutOrElse({
      duration: Duration.millis(timeoutMs),
      orElse: () =>
        Effect.fail(
          timeoutError(`ACP ${method} timed out after ${timeoutMs} ms`)
        ),
    })
  );
};

/**
 * Runs a `session/load` restore with replay-idle readiness:
 *
 * - The RPC response fiber is forked into `scope`, so a provisional win below
 *   leaves the real request running (still bounded by `timeoutMs`).
 * - Once replay activity has started (`replayTracker`), a silent gap of
 *   `idleGapMs` wins the race provisionally: the caller treats the session as
 *   loaded, clears the attach suppression, and proceeds with the turn.
 * - When the provisional win happens, a scoped background fiber keeps awaiting
 *   the real response and hands late `configOptions` to `onLateConfigOptions`;
 *   closing the connection scope (recycle/shutdown) cancels it.
 */
export const runLoadSessionWithReplayIdle = <E>(options: {
  readonly request: (
    method: string,
    params: unknown
  ) => Effect.Effect<unknown, E>;
  readonly params: unknown;
  readonly replayTracker: AcpReplayIdleTracker;
  readonly idleGapMs: number;
  readonly timeoutMs: number;
  readonly timeoutError: (message: string) => E;
  readonly scope: Scope.Scope;
  readonly onLateConfigOptions?:
    | ((configOptions: readonly ConfigOptionDto[]) => Effect.Effect<void>)
    | undefined;
}): Effect.Effect<
  { readonly result: unknown; readonly provisional: boolean },
  E
> =>
  Effect.gen(function* () {
    const { replayTracker, scope, timeoutError, timeoutMs } = options;
    replayTracker.reset();
    const responseFiber = yield* options
      .request("session/load", options.params)
      .pipe(
        Effect.timeoutOrElse({
          duration: Duration.millis(timeoutMs),
          orElse: () =>
            Effect.fail(
              timeoutError(`ACP session/load timed out after ${timeoutMs} ms`)
            ),
        }),
        Effect.forkIn(scope)
      );
    const awaitResponse = Fiber.join(responseFiber).pipe(
      Effect.map((result) => ({ provisional: false, result }) as const)
    );
    const idleFiber = yield* Effect.gen(function* () {
      while (true) {
        const last = replayTracker.lastReplayActivityAt();
        if (last !== undefined && Date.now() - last >= options.idleGapMs) {
          return { provisional: true, result: {} } as const;
        }
        yield* Effect.sleep(REPLAY_IDLE_POLL_MS);
      }
    }).pipe(Effect.forkIn(scope));
    const awaitReplayIdle = Fiber.join(idleFiber);
    const winner = yield* Effect.raceFirst(awaitResponse, awaitReplayIdle).pipe(
      Effect.timeoutOrElse({
        duration: Duration.millis(timeoutMs),
        orElse: () =>
          Effect.fail(
            timeoutError(`ACP session/load timed out after ${timeoutMs} ms`)
          ),
      }),
      Effect.ensuring(Fiber.interrupt(idleFiber).pipe(Effect.ignore)),
      Effect.onExit((exit) =>
        Exit.isSuccess(exit) && exit.value.provisional
          ? Effect.void
          : Fiber.interrupt(responseFiber).pipe(Effect.ignore)
      )
    );
    if (winner.provisional && options.onLateConfigOptions !== undefined) {
      const onLateConfigOptions = options.onLateConfigOptions;
      yield* Fiber.join(responseFiber).pipe(
        Effect.flatMap((result) => {
          const configOptions = extractConfigOptions(result);
          return configOptions.length > 0
            ? onLateConfigOptions(configOptions)
            : Effect.void;
        }),
        Effect.ignore,
        Effect.forkIn(scope)
      );
    }
    return winner;
  });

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

const tryOpenSavedSession = <E>(
  options: AcpSetupOptions<E> & {
    readonly method: "session/load" | "session/resume";
    readonly sessionId: string;
    readonly supportsList: boolean;
  }
): Effect.Effect<
  | {
      readonly ok: true;
      readonly cwd: string;
      readonly configOptions: readonly ConfigOptionDto[];
    }
  | { readonly ok: false; readonly reason: string },
  never
> =>
  Effect.gen(function* () {
    const runAttempt = (targetCwd: string): Effect.Effect<unknown, E> => {
      const params = {
        sessionId: options.sessionId,
        cwd: targetCwd,
        mcpServers: [...(options.mcpServers ?? [])],
      };
      if (
        options.method === "session/load" &&
        options.replayTracker !== undefined &&
        options.loadScope !== undefined &&
        options.timeoutError !== undefined
      ) {
        return runLoadSessionWithReplayIdle({
          request: options.request,
          params,
          replayTracker: options.replayTracker,
          idleGapMs:
            options.sessionLoadReplayIdleGapMs ??
            DEFAULT_SESSION_LOAD_REPLAY_IDLE_GAP_MS,
          timeoutMs: options.startupTimeoutMs ?? DEFAULT_STARTUP_TIMEOUT_MS,
          timeoutError: options.timeoutError,
          scope: options.loadScope,
          ...(options.onLateConfigOptions === undefined
            ? {}
            : { onLateConfigOptions: options.onLateConfigOptions }),
        }).pipe(Effect.map(({ result }) => result));
      }
      return withStartupTimeout(
        options,
        options.method,
        options.request(options.method, params)
      );
    };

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
          runAttempt(targetCwd).pipe(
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
        // Any exit — success, RPC failure, or startup timeout — clears the
        // attach suppression so the workspace is never left reattaching.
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
    const initRaw = yield* withStartupTimeout(
      options,
      "initialize",
      options.request("initialize", {
        protocolVersion: 1,
        clientInfo: { name: "sakti-code", version: "0.1.0" },
        ...(options.clientCapabilities === undefined
          ? {}
          : { clientCapabilities: options.clientCapabilities }),
      })
    );
    const init = (initRaw ?? {}) as AcpInitializeResult;
    const caps = init.agentCapabilities;
    const supportsLoad = caps?.loadSession === true;
    const supportsResume = caps?.sessionCapabilities?.resume != null;
    const supportsList = caps?.sessionCapabilities?.list != null;
    const supportsNativeRestore = supportsLoad || supportsResume;

    let restoreError: string | undefined;
    if (options.savedSessionId) {
      const method = selectRestoreMethod({
        preference: options.resumePreference ?? "load",
        supportsLoad,
        supportsResume,
      });
      if (method !== undefined) {
        const opened = yield* tryOpenSavedSession({
          ...options,
          method,
          sessionId: options.savedSessionId,
          supportsList,
          mcpServers,
        });
        if (opened.ok) {
          return {
            kind: method === "session/load" ? "load" : "resume",
            sessionId: options.savedSessionId,
            cwd: opened.cwd,
            configOptions: yield* preferSafePermissionMode(
              options,
              options.savedSessionId,
              opened.configOptions
            ),
            supportsNativeRestore,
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

    const sessionResult = yield* withStartupTimeout(
      options,
      "session/new",
      options.request("session/new", {
        cwd: options.cwd,
        mcpServers: [...mcpServers],
        ...(instructionsMeta(options) === undefined
          ? {}
          : { _meta: instructionsMeta(options) }),
      })
    );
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
      configOptions: yield* preferSafePermissionMode(
        options,
        sessionId,
        extractConfigOptions(sessionResult)
      ),
      supportsNativeRestore,
      ...(restoreError !== undefined ? { restoreError } : {}),
    };
  });
