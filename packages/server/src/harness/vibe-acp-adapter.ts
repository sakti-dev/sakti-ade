import { Effect, Schedule, Schema } from "effect";

export class VibeAcpError extends Schema.TaggedError<VibeAcpError>()("VibeAcpError", {
  message: Schema.String,
  code: Schema.optional(Schema.Number),
}) {}

export interface VibeSessionHandle {
  readonly sessionId: string;
  readonly workspaceId: string;
  readonly harness: string;
}

export interface VibeAcpTransport {
  readonly spawn: (workspaceId: string) => Effect.Effect<void, VibeAcpError>;
  readonly teardown: (workspaceId: string) => Effect.Effect<void>;
  readonly request: <T = unknown>(
    workspaceId: string,
    method: string,
    params: unknown,
  ) => Effect.Effect<T, VibeAcpError>;
}

export interface VibeAcpAdapterOptions {
  readonly transport: VibeAcpTransport;
  readonly harnessName?: string;
  readonly maxCrashRetries?: number;
}

export interface VibeAcpAdapter {
  readonly ensureSession: (
    workspaceId: string,
    existingSessionId?: string | null,
    handoffContext?: string,
  ) => Effect.Effect<VibeSessionHandle, VibeAcpError>;
  readonly prompt: (
    workspaceId: string,
    text: string,
    handoffContext?: string,
  ) => Effect.Effect<{ readonly stopReason: string }, VibeAcpError>;
  readonly cancel: (workspaceId: string) => Effect.Effect<void, VibeAcpError>;
  readonly replyPermission: (
    workspaceId: string,
    permissionId: string,
    optionId: string,
  ) => Effect.Effect<void, VibeAcpError>;
  readonly archiveWorkspace: (workspaceId: string) => Effect.Effect<void>;
  readonly getActiveSession: (workspaceId: string) => VibeSessionHandle | undefined;
}

const DEFAULT_MAX_CRASH_RETRIES = 2;

export const createVibeAcpAdapter = (options: VibeAcpAdapterOptions): VibeAcpAdapter => {
  const harnessName = options.harnessName ?? "vibe-acp";
  const maxRetries = options.maxCrashRetries ?? DEFAULT_MAX_CRASH_RETRIES;
  const sessions = new Map<string, VibeSessionHandle>();
  const archived = new Set<string>();

  const initializeAndOpenSession = (
    workspaceId: string,
    existingSessionId?: string | null,
    handoffContext?: string,
  ): Effect.Effect<VibeSessionHandle, VibeAcpError> =>
    Effect.gen(function* () {
      yield* options.transport.spawn(workspaceId);
      yield* options.transport.request(workspaceId, "initialize", {
        protocolVersion: 1,
        clientInfo: { name: "sakti-code", version: "0.1.0" },
      });

      if (existingSessionId) {
        const loaded = yield* options.transport
          .request<{ readonly sessionId?: string }>(workspaceId, "session/load", {
            sessionId: existingSessionId,
          })
          .pipe(Effect.option);

        if (loaded._tag === "Some") {
          const handle: VibeSessionHandle = {
            sessionId: loaded.value.sessionId ?? existingSessionId,
            workspaceId,
            harness: harnessName,
          };
          sessions.set(workspaceId, handle);
          return handle;
        }
      }

      // Fallback to session/new with compact handoff from SQLite when session/load
      // is unavailable, expired, or switching harnesses.
      const created = yield* options.transport.request<{ readonly sessionId: string }>(
        workspaceId,
        "session/new",
        {
          workspaceId,
          ...(handoffContext ? { handoff: handoffContext } : {}),
        },
      );

      const handle: VibeSessionHandle = {
        sessionId: created.sessionId,
        workspaceId,
        harness: harnessName,
      };
      sessions.set(workspaceId, handle);
      return handle;
    });

  const ensureSession = (
    workspaceId: string,
    existingSessionId?: string | null,
    handoffContext?: string,
  ): Effect.Effect<VibeSessionHandle, VibeAcpError> =>
    Effect.gen(function* () {
      archived.delete(workspaceId);
      const current = sessions.get(workspaceId);
      if (current) {
        return current;
      }
      return yield* initializeAndOpenSession(workspaceId, existingSessionId, handoffContext);
    });

  const prompt = (
    workspaceId: string,
    text: string,
    handoffContext?: string,
  ): Effect.Effect<{ readonly stopReason: string }, VibeAcpError> => {
    const runOnce = Effect.gen(function* () {
      const session = yield* ensureSession(workspaceId, undefined, handoffContext);
      return yield* options.transport.request<{ readonly stopReason: string }>(
        workspaceId,
        "session/prompt",
        {
          sessionId: session.sessionId,
          prompt: [{ type: "text", text }],
        },
      );
    }).pipe(
      Effect.tapError(() =>
        Effect.sync(() => {
          sessions.delete(workspaceId);
        }),
      ),
    );

    return runOnce.pipe(
      Effect.retry({
        schedule: Schedule.recurs(maxRetries),
        while: () => !archived.has(workspaceId),
      }),
    );
  };

  const cancel = (workspaceId: string): Effect.Effect<void, VibeAcpError> =>
    Effect.gen(function* () {
      const session = sessions.get(workspaceId);
      if (!session) {
        return;
      }
      yield* options.transport.request(workspaceId, "session/cancel", {
        sessionId: session.sessionId,
      });
    });

  const replyPermission = (
    workspaceId: string,
    permissionId: string,
    optionId: string,
  ): Effect.Effect<void, VibeAcpError> =>
    Effect.gen(function* () {
      const session = sessions.get(workspaceId);
      if (!session) {
        return;
      }
      yield* options.transport.request(workspaceId, "session/request_permission", {
        sessionId: session.sessionId,
        permissionId,
        outcome: { outcome: "selected", optionId },
      });
    });

  const archiveWorkspace = (workspaceId: string): Effect.Effect<void> =>
    Effect.gen(function* () {
      archived.add(workspaceId);
      sessions.delete(workspaceId);
      yield* options.transport.teardown(workspaceId);
    });

  return {
    ensureSession,
    prompt,
    cancel,
    replyPermission,
    archiveWorkspace,
    getActiveSession: (workspaceId) => sessions.get(workspaceId),
  };
};
