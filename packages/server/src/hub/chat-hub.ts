import { randomUUID } from "node:crypto";

import {
  Context,
  Deferred,
  Duration,
  Effect,
  Exit,
  Layer,
  Scope,
  Schema,
} from "effect";
import { ChildProcessSpawner } from "effect/process";
import type { Socket, SocketError } from "effect/socket/Socket";

import {
  connect,
  harnessCommand,
  type AcpConnection,
  type AcpConnectionError,
} from "../harness/acp-client.ts";
import {
  isThinkingConfigId,
  normalizeConfigOptions,
  selectedFromConfigOptions,
  withConfigValue,
} from "../harness/acp-config-options.ts";
import type {
  AcpMcpServer,
  AcpSessionStarted,
} from "../harness/acp-session-setup.ts";
import {
  AcpContextTimeline,
  toUsageEvent,
  type AcpContextUsage,
} from "../harness/context-timeline.ts";
import {
  HistoryStore,
  type MissionRowCreate,
} from "../history/history-store.ts";
import {
  buildBuildPrompt,
  buildConflictRecoveryPrompt,
  buildReviewPrompt,
  buildSpecifyPrompt,
  extractReviewFindings,
  MAX_REVIEW_ROUNDS,
  parseReviewVerdict,
  type MissionPromptContext,
} from "../mission/mission-prompts.ts";
import {
  missionError,
  type CreateMissionInput,
  type MissionActionOutcome,
  type MissionError,
  type MissionToolExecutor,
  type TransitionMissionInput,
} from "../mission/mission-service.ts";
import type {
  AcpToolKind,
  BlockPayload,
  BlockPayloadNotice,
  ClientCommand,
  ConfigOptionDto,
  InterruptedWorkspaceDto,
  MissionAction,
  MissionApprovalDto,
  MissionChangeReason,
  MissionConflictDto,
  ProjectWithWorkspacesDto,
  ServerEvent,
  WorkspaceRowDto,
} from "../protocol.ts";
import { ScriptRunner } from "../scripts/script-runner.ts";
import { readRangeDiff } from "../worktree/git.ts";
import {
  archiveMissionWorktree,
  createMissionWorktree,
  mergeMissionBranch,
  renameMissionBranch,
} from "../worktree/worktree-manager.ts";

export class ChatHubError extends Schema.TaggedError<ChatHubError>()(
  "ChatHubError",
  {
    message: Schema.String,
  }
) {}

/** Default wait for an in-flight `session/prompt` to unwind after cancel. */
const DEFAULT_CANCEL_UNWIND_TIMEOUT_MS = 3000;

const CONTINUATION_PROMPT_MAX_CHARS = 500;

/**
 * Compact prompt sent to a workspace whose latest turn ended `interrupted`
 * when it is resumed (single new turn; the harness side replays session state
 * via `session/load` or a fresh session + SQLite handoff).
 */
const buildContinuationPrompt = (info: InterruptedWorkspaceDto): string =>
  `The previous turn was interrupted by an application restart before it completed. Continue the original request from where it stopped without repeating completed work. Original request: ${info.userText.slice(0, CONTINUATION_PROMPT_MAX_CHARS)}`;

/** `/compact` (optionally with instructions) runs as an `absorbCompaction` turn. */
const isCompactionRequest = (text: string): boolean => {
  const trimmed = text.trim();
  return trimmed === "/compact" || trimmed.startsWith("/compact ");
};

/** Project row as returned by `HistoryStore.getProjectById`. */
type ProjectRow = ProjectWithWorkspacesDto;

interface Subscriber {
  readonly send: (event: ServerEvent) => Effect.Effect<void, unknown>;
}

interface ActiveTurn {
  turnId: string;
  /** Role brief of the Mission lifecycle turn this run belongs to. */
  missionStep?: "review" | undefined;
  /** Streamed agent text, used to read the Adversarial Review verdict. */
  transcript: string;
  cancelRequested: boolean;
  /** `/compact` turn: raw compaction chunks collapse into one notice block. */
  absorbCompaction: boolean;
  /** Failure detail captured from the failed prompt for the error notice. */
  compactionError?: string | undefined;
  compactionNoticeWritten: boolean;
  openBlocks: Map<
    "text" | "thinking",
    { readonly blockId: string; readonly seq: number }
  >;
  toolCalls: Map<string, Extract<BlockPayload, { kind: "tool_call" }>>;
}

interface AcpToolLocation {
  readonly path: string;
  readonly line?: number;
}

interface AcpUpdateFrame {
  readonly sessionUpdate?: string;
  readonly content?:
    | { readonly type?: string; readonly text?: string }
    | readonly unknown[];
  readonly toolCallId?: string;
  readonly title?: string;
  readonly name?: string;
  readonly kind?: string;
  readonly status?: string;
  readonly rawInput?: unknown;
  readonly rawOutput?: unknown;
  readonly locations?: readonly AcpToolLocation[];
  readonly options?: readonly {
    readonly optionId: string;
    readonly name: string;
  }[];
  // `usage_update`: coalesced context metrics (`null` = unknown).
  readonly used?: unknown;
  readonly size?: unknown;
  // `config_option_update`: single change or a full refreshed option list.
  readonly configId?: string;
  readonly value?: unknown;
  readonly configOptions?: unknown;
}

const asAcpToolStatus = (
  status: string | undefined
): "pending" | "completed" | "error" => {
  if (status === "completed") {
    return "completed";
  }
  if (status === "failed" || status === "error") {
    return "error";
  }
  return "pending";
};

const ACP_TOOL_KINDS = new Set<AcpToolKind>([
  "read",
  "edit",
  "delete",
  "move",
  "search",
  "execute",
  "think",
  "fetch",
  "command",
  "other",
]);

const asToolKind = (kind: string | undefined): AcpToolKind =>
  kind && ACP_TOOL_KINDS.has(kind as AcpToolKind)
    ? (kind as AcpToolKind)
    : "other";

const extractToolOutput = (update: AcpUpdateFrame): string | undefined => {
  if (Array.isArray(update.content)) {
    const texts: string[] = [];
    for (const block of update.content) {
      if (
        block &&
        typeof block === "object" &&
        (block as { type?: unknown }).type === "content"
      ) {
        const inner = (
          block as { content?: { type?: unknown; text?: unknown } }
        ).content;
        if (inner?.type === "text" && typeof inner.text === "string") {
          texts.push(inner.text);
        }
      }
    }
    if (texts.length > 0) {
      return texts.join("\n");
    }
  }
  if (update.rawOutput === undefined || update.rawOutput === null) {
    return undefined;
  }
  if (typeof update.rawOutput === "string") {
    return update.rawOutput;
  }
  if (typeof update.rawOutput === "object") {
    const out = update.rawOutput as {
      stdout?: unknown;
      stderr?: unknown;
      error?: unknown;
    };
    if (typeof out.stdout === "string" || typeof out.stderr === "string") {
      return [out.stdout, out.stderr]
        .filter((v): v is string => typeof v === "string" && v.length > 0)
        .join("\n");
    }
    if (typeof out.error === "string") {
      return out.error;
    }
  }
  try {
    return JSON.stringify(update.rawOutput);
  } catch {
    return undefined;
  }
};

const extractExitCode = (rawOutput: unknown): number | undefined => {
  if (!rawOutput || typeof rawOutput !== "object") {
    return undefined;
  }
  const code = (rawOutput as { exitCode?: unknown }).exitCode;
  return typeof code === "number" && Number.isInteger(code) ? code : undefined;
};

const inferToolName = (
  update: AcpUpdateFrame,
  prevToolName: string | undefined,
  title: string,
  toolKind: AcpToolKind
): string | undefined => {
  if (typeof update.name === "string" && update.name.trim().length > 0) {
    return update.name.trim();
  }
  if (prevToolName) {
    return prevToolName;
  }
  const colonIdx = title.indexOf(":");
  if (colonIdx > 0) {
    const prefix = title.slice(0, colonIdx).trim();
    if (prefix.length > 0 && !prefix.includes(" ")) {
      return prefix;
    }
  }
  return toolKind === "execute"
    ? "bash"
    : toolKind === "other"
      ? undefined
      : toolKind;
};

const mergeToolCallPayload = (
  prev: Extract<BlockPayload, { kind: "tool_call" }> | undefined,
  update: AcpUpdateFrame
): Extract<BlockPayload, { kind: "tool_call" }> => {
  const title =
    update.title !== undefined && update.title.length > 0
      ? update.title
      : (prev?.title ?? "");
  const toolKind =
    update.kind !== undefined
      ? asToolKind(update.kind)
      : (prev?.toolKind ?? "other");
  const toolName = inferToolName(update, prev?.toolName, title, toolKind);
  const rawInput =
    update.rawInput !== undefined ? update.rawInput : prev?.rawInput;
  const output = extractToolOutput(update) ?? prev?.output;
  const exitCode = extractExitCode(update.rawOutput) ?? prev?.exitCode;
  const locations =
    update.locations && update.locations.length > 0
      ? update.locations
      : prev?.locations;

  return {
    kind: "tool_call",
    toolCallId: update.toolCallId ?? "",
    title,
    toolKind,
    status: asAcpToolStatus(update.status),
    ...(toolName !== undefined ? { toolName } : {}),
    ...(rawInput !== undefined ? { rawInput } : {}),
    ...(output !== undefined ? { output } : {}),
    ...(exitCode !== undefined ? { exitCode } : {}),
    ...(locations !== undefined ? { locations } : {}),
  };
};

export class ChatHub extends Context.Service<
  ChatHub,
  {
    readonly subscribe: (
      subscriber: Subscriber
    ) => Effect.Effect<void, never, Scope.Scope>;
    readonly registerConnection: (
      socket: Socket,
      readCommand: (chunk: string | Uint8Array) => ClientCommand | undefined
    ) => Effect.Effect<
      void,
      SocketError,
      ChildProcessSpawner.ChildProcessSpawner
    >;
    readonly broadcast: (event: ServerEvent) => Effect.Effect<void>;
    readonly handleCommand: (
      command: ClientCommand
    ) => Effect.Effect<void, never, ChildProcessSpawner.ChildProcessSpawner>;
    /** `/mcp` tool surface: Plan delegates, Mission reports its lifecycle. */
    readonly missionTools: MissionToolExecutor;
    /** Desktop Mission actions (approve, merge, mark done, archive). */
    readonly missionAction: (
      workspaceId: string,
      action: MissionAction
    ) => Effect.Effect<
      MissionActionOutcome,
      MissionError,
      ChildProcessSpawner.ChildProcessSpawner
    >;
    /** Mission row for HTTP/MCP reads; null when the id is unknown. */
    readonly getMissionRow: (
      workspaceId: string
    ) => Effect.Effect<WorkspaceRowDto | null>;
  }
>()("@sakti/ChatHub") {
  static readonly layer = (options: {
    readonly harnessScriptPath: string;
    /** Root for managed Mission worktrees (`<userData>/worktrees`). */
    readonly worktreesRoot: string;
    /** Built-in `/mcp` server advertised on ACP `session/new`. */
    readonly mcpServersFor?:
      | ((workspaceId: string) => readonly AcpMcpServer[])
      | undefined;
    readonly cancelUnwindTimeoutMs?: number | undefined;
    /**
     * Dialect hook (Ticket 05, `agy`): drop pre-compaction `usage_update`
     * frames during `/compact` and reset `used` on success instead of trusting
     * stale summarization numbers.
     */
    readonly compactionUsageIsStale?: boolean | undefined;
  }): Layer.Layer<
    ChatHub,
    never,
    HistoryStore | ScriptRunner | ChildProcessSpawner.ChildProcessSpawner
  > =>
    Layer.effect(
      ChatHub,
      Effect.gen(function* () {
        const historyStore = yield* HistoryStore;
        const scriptRunner = yield* ScriptRunner;
        // Captured so Mission helpers can fork turns without leaking the
        // spawner requirement into the `/mcp` transport signature.
        const spawner = yield* ChildProcessSpawner.ChildProcessSpawner;
        // Turn fibers outlive the WS request that spawned them: fork onto the
        // hub's own layer scope, torn down only when the layer closes.
        const hubScope = yield* Scope.Scope;

        const subscribers = new Set<Subscriber>();
        const activeTurns = new Map<string, ActiveTurn>();
        interface PendingPermission {
          readonly workspaceId: string;
          readonly turnId: string;
          readonly payload: Extract<BlockPayload, { kind: "permission" }>;
          readonly deferred: Deferred.Deferred<unknown>;
          claimed: boolean;
        }

        const connections = new Map<string, AcpConnection>();
        const connectionScopes = new Map<string, Scope.Closeable>();
        const pendingPermissions = new Map<string, PendingPermission>();
        const reattachingWorkspaces = new Set<string>();
        const initializedSessions = new Set<string>();
        // When `build` calls `/mcp transition_mission({ to: "review" })`
        // inside its own active turn, defer launching the fresh review session
        // until that build turn unwinds in `endTurn` instead of killing it
        // mid-HTTP response.
        const pendingReviews = new Set<string>();
        // One deferred per in-flight `session/prompt`, keyed by turnId and
        // resolved when that turn's prompt unwinds (success or failure).
        // `unwindingByWorkspace` tracks the per-workspace turnId whose prompt
        // has not yet unwound, so a replacement turn (cancel + immediate
        // re-send) can wait for — or recycle — the harness before prompting
        // instead of interleaving prompts or tripping the old watchdog.
        const unwinds = new Map<string, Deferred.Deferred<void>>();
        const unwindingByWorkspace = new Map<string, string>();
        const cancelUnwindTimeoutMs =
          options.cancelUnwindTimeoutMs ?? DEFAULT_CANCEL_UNWIND_TIMEOUT_MS;
        const compactionUsageIsStale = options.compactionUsageIsStale === true;
        const HARNESS_ID = "vibe-acp";

        // Per-workspace usage coalescing and the last-known session config
        // options (display cache; refreshed on every session open).
        const timelines = new Map<string, AcpContextTimeline>();
        const configByWorkspace = new Map<string, readonly ConfigOptionDto[]>();

        const broadcast = (event: ServerEvent): Effect.Effect<void> =>
          Effect.forEach(
            [...subscribers],
            (subscriber) => Effect.ignore(subscriber.send(event)),
            {
              discard: true,
            }
          );

        const subscribe = (
          subscriber: Subscriber
        ): Effect.Effect<void, never, Scope.Scope> =>
          Effect.acquireRelease(
            Effect.sync(() => {
              subscribers.add(subscriber);
            }),
            () =>
              Effect.sync(() => {
                subscribers.delete(subscriber);
              })
          );

        const settleOpenBlock = (
          active: ActiveTurn,
          kind: "text" | "thinking"
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const open = active.openBlocks.get(kind);
            if (open === undefined) {
              return;
            }
            yield* Effect.orDie(historyStore.settleBlock(open.blockId));
            active.openBlocks.delete(kind);
          });

        const handleChunk = (
          workspaceId: string,
          active: ActiveTurn,
          kind: "text" | "thinking",
          text: string
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            if (text.length === 0) {
              return;
            }
            if (kind === "text") {
              // Mission review turns are judged by their streamed text.
              active.transcript += text;
            }
            const otherKind = kind === "text" ? "thinking" : "text";
            yield* settleOpenBlock(active, otherKind);
            const payload: BlockPayload =
              kind === "text"
                ? { kind: "text", text }
                : { kind: "thinking", text };
            const open = active.openBlocks.get(kind);
            if (open === undefined) {
              const written = yield* Effect.orDie(
                historyStore.appendStreamingBlock(
                  workspaceId,
                  active.turnId,
                  kind,
                  payload
                )
              );
              active.openBlocks.set(kind, {
                blockId: written.blockId,
                seq: written.seq,
              });
              yield* broadcast({
                type: "acp.update",
                workspaceId,
                turnId: active.turnId,
                seq: written.seq,
                blockId: written.blockId,
                payload,
                settled: false,
              });
              return;
            }
            yield* Effect.orDie(
              historyStore.appendToStreamingBlock(open.blockId, payload)
            );
            yield* broadcast({
              type: "acp.update",
              workspaceId,
              turnId: active.turnId,
              seq: open.seq,
              blockId: open.blockId,
              payload,
              settled: false,
            });
          });

        const handleToolCall = (
          workspaceId: string,
          active: ActiveTurn,
          update: AcpUpdateFrame
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            if (update.toolCallId === undefined) {
              return;
            }
            // Close any preceding text/thinking block so prose after tool calls
            // gets its own blockId/seq instead of appending to pre-tool prose.
            yield* settleOpenBlock(active, "thinking");
            yield* settleOpenBlock(active, "text");
            const payload = mergeToolCallPayload(
              active.toolCalls.get(update.toolCallId),
              update
            );
            active.toolCalls.set(update.toolCallId, payload);
            console.log("[chat-hub] tool_call", {
              workspaceId,
              toolCallId: payload.toolCallId,
              toolName: payload.toolName,
              title: payload.title,
              toolKind: payload.toolKind,
              status: payload.status,
            });
            const written = yield* Effect.orDie(
              historyStore.upsertToolBlock(
                workspaceId,
                active.turnId,
                update.toolCallId,
                payload
              )
            );
            yield* broadcast({
              type: "acp.update",
              workspaceId,
              turnId: active.turnId,
              seq: written.seq,
              blockId: written.blockId,
              payload,
              settled: payload.status !== "pending",
            });
          });

        const handlePermissionRequest = (
          workspaceId: string,
          active: ActiveTurn,
          update: AcpUpdateFrame
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const permissionOptions = (update.options ?? []).map((option) => ({
              optionId: option.optionId,
              label: option.name,
            }));
            const permissionId = yield* Effect.orDie(
              historyStore.createPendingPermission({
                workspaceId,
                turnId: active.turnId,
                toolCallId: update.toolCallId ?? "",
                title: update.title ?? "Permission required",
                options: permissionOptions,
              })
            );
            yield* broadcast({
              type: "permission.request",
              permissionId,
              workspaceId,
              turnId: active.turnId,
              title: update.title ?? "Permission required",
              options: permissionOptions,
            });
            yield* broadcast({
              type: "workspace.status",
              workspaceId,
              status: "needs_approval",
            });
          });

        const handleNotification = (
          workspaceId: string,
          method: string,
          params: unknown
        ): Effect.Effect<void> => {
          if (method !== "session/update") {
            return Effect.void;
          }
          const update = (params as { update?: AcpUpdateFrame } | undefined)
            ?.update;
          if (update === undefined) {
            return Effect.void;
          }
          if (reattachingWorkspaces.has(workspaceId)) {
            return Effect.void;
          }
          // Workspace-scoped updates flow outside turns as well (no active
          // turn required), never during `session/load` replay.
          if (update.sessionUpdate === "usage_update") {
            return applyUsage(
              workspaceId,
              timelineFor(workspaceId).handleUsageUpdate(update)
            );
          }
          if (update.sessionUpdate === "config_option_update") {
            return handleConfigOptionUpdate(workspaceId, update);
          }
          const active = activeTurns.get(workspaceId);
          if (active === undefined) {
            return Effect.void;
          }
          const chunkText =
            update.content && !Array.isArray(update.content)
              ? ((update.content as { text?: string }).text ?? "")
              : "";
          switch (update.sessionUpdate) {
            case "agent_message_chunk": {
              if (active.absorbCompaction) {
                // Raw compaction churn stays out of normal chat bubbles; it
                // settles into the single notice block at turn end.
                return Effect.void;
              }
              return handleChunk(workspaceId, active, "text", chunkText);
            }
            case "agent_thought_chunk": {
              if (active.absorbCompaction) {
                return Effect.void;
              }
              return handleChunk(workspaceId, active, "thinking", chunkText);
            }
            case "tool_call":
            case "tool_call_update": {
              return handleToolCall(workspaceId, active, update);
            }
            case "request_permission": {
              return handlePermissionRequest(workspaceId, active, update);
            }
            default: {
              return Effect.void;
            }
          }
        };

        // Acquiring `socket.reader` performs the WebSocket handshake; it must
        // happen synchronously in the HTTP handler, before it returns a
        // response, or the empty response corrupts the raw socket. Reader,
        // writer, subscription, and the pump fiber all live on the hub scope
        // so they outlive the request and die with the server.
        const registerConnection = (
          socket: Socket,
          readCommand: (chunk: string | Uint8Array) => ClientCommand | undefined
        ): Effect.Effect<
          void,
          SocketError,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* () {
            const reader = yield* socket.reader.pipe(Scope.provide(hubScope));
            const writer = yield* socket.writer.pipe(Scope.provide(hubScope));

            const subscriber: Subscriber = {
              send: (event: ServerEvent) => writer.write(JSON.stringify(event)),
            };
            yield* Effect.gen(function* () {
              yield* Effect.acquireRelease(
                Effect.sync(() => {
                  subscribers.add(subscriber);
                }),
                () =>
                  Effect.sync(() => {
                    subscribers.delete(subscriber);
                  })
              );
              const pump: Effect.Effect<
                void,
                SocketError,
                ChildProcessSpawner.ChildProcessSpawner
              > = Effect.flatMap(reader.pull, (batch) =>
                Effect.forEach(
                  batch,
                  (chunk) =>
                    Effect.gen(function* () {
                      const command = readCommand(chunk);
                      if (command !== undefined) {
                        yield* handleCommand(command);
                      }
                    }),
                  { discard: true }
                ).pipe(Effect.andThen(pump))
              );
              yield* pump.pipe(Effect.forkIn(hubScope));
              // On every connect, surface workspaces whose latest turn ended
              // `interrupted` so clients can offer Resume All.
              yield* emitInterruptedSummary();
            }).pipe(Scope.provide(hubScope));
          });

        const getOrCreateConnection = (
          workspaceId: string
        ): Effect.Effect<
          AcpConnection,
          ChatHubError,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* () {
            const existing = connections.get(workspaceId);
            if (existing !== undefined) {
              return existing;
            }
            const sessionInfo = yield* Effect.orDie(
              historyStore.getWorkspaceSession(workspaceId)
            );
            const scope = yield* Scope.make();
            const connection = yield* connect({
              command: harnessCommand(options.harnessScriptPath),
              cwd: sessionInfo?.cwd,
              savedSessionId: sessionInfo?.harnessSessionId,
              mcpServers: options.mcpServersFor?.(workspaceId) ?? [],
              onAttachChange: (attaching) => {
                if (attaching) {
                  reattachingWorkspaces.add(workspaceId);
                } else {
                  reattachingWorkspaces.delete(workspaceId);
                }
              },
              onNotification: (notification) =>
                handleNotification(
                  workspaceId,
                  notification.method,
                  notification.params
                ),
              onRequest: (method, params) =>
                Effect.gen(function* () {
                  if (method !== "session/request_permission") {
                    return {};
                  }
                  const active = activeTurns.get(workspaceId);
                  if (active === undefined) {
                    return { outcome: { outcome: "cancelled" } };
                  }
                  const p = params as {
                    toolCall?: { toolCallId?: string; title?: string };
                    options?: { optionId?: string; name?: string }[];
                  };
                  const toolCallId = p.toolCall?.toolCallId ?? "";
                  const knownTool = toolCallId
                    ? active.toolCalls.get(toolCallId)
                    : undefined;
                  const resolvedTitle =
                    p.toolCall?.title && p.toolCall.title.length > 0
                      ? p.toolCall.title
                      : knownTool?.title && knownTool.title.length > 0
                        ? knownTool.title
                        : "Permission requested";
                  const permissionId = randomUUID();
                  const permissionPayload: Extract<
                    BlockPayload,
                    { kind: "permission" }
                  > = {
                    kind: "permission",
                    toolCallId: toolCallId || permissionId,
                    title: resolvedTitle,
                    options: (p.options ?? []).map((o) => ({
                      optionId: o.optionId ?? "allow",
                      label: o.name ?? o.optionId ?? "Allow",
                    })),
                  };
                  const deferred = yield* Deferred.make<unknown>();
                  pendingPermissions.set(permissionId, {
                    claimed: false,
                    deferred,
                    payload: permissionPayload,
                    turnId: active.turnId,
                    workspaceId,
                  });
                  console.log("[chat-hub] permission.request", {
                    workspaceId,
                    turnId: active.turnId,
                    permissionId,
                    toolCallId: permissionPayload.toolCallId,
                    title: resolvedTitle,
                    options: (p.options ?? []).map((o) => o.optionId),
                  });
                  yield* broadcast({
                    type: "acp.update",
                    workspaceId,
                    turnId: active.turnId,
                    seq: 0,
                    blockId: permissionId,
                    settled: false,
                    payload: permissionPayload,
                  });
                  yield* broadcast({
                    type: "workspace.status",
                    workspaceId,
                    status: "needs_approval",
                  });
                  const reply = yield* Deferred.await(deferred);
                  pendingPermissions.delete(permissionId);
                  return reply;
                }),
            }).pipe(
              Scope.provide(scope),
              Effect.catchTag("AcpConnectionError", (error) =>
                Effect.gen(function* () {
                  yield* Scope.close(scope, Exit.void);
                  connections.delete(workspaceId);
                  return yield* new ChatHubError({ message: error.message });
                })
              )
            );
            connections.set(workspaceId, connection);
            connectionScopes.set(workspaceId, scope);
            return connection;
          });

        /**
         * Kills a workspace's ACP subprocess and forgets its warm state so the
         * next turn spawns a fresh harness. Used when a cancelled
         * `session/prompt` fails to unwind in time or a prompt fails. Also
         * releases the stuck turn's unwind waiters: a recycled harness can
         * never answer its prompt, so awaited turns must stop blocking.
         */
        const recycleConnection = (workspaceId: string): Effect.Effect<void> =>
          Effect.gen(function* () {
            const stuckTurnId = unwindingByWorkspace.get(workspaceId);
            if (stuckTurnId !== undefined) {
              unwindingByWorkspace.delete(workspaceId);
              const stuck = unwinds.get(stuckTurnId);
              if (stuck !== undefined) {
                unwinds.delete(stuckTurnId);
                yield* Deferred.succeed(stuck, undefined).pipe(Effect.asVoid);
              }
            }
            const scope = connectionScopes.get(workspaceId);
            connectionScopes.delete(workspaceId);
            connections.delete(workspaceId);
            initializedSessions.delete(workspaceId);
            reattachingWorkspaces.delete(workspaceId);
            if (scope !== undefined) {
              yield* Effect.ignore(Scope.close(scope, Exit.void));
            }
            console.log("[chat-hub] connection.recycled", { workspaceId });
          });

        const emitQueueUpdated = (workspaceId: string): Effect.Effect<void> =>
          Effect.gen(function* () {
            const messages = yield* Effect.orDie(
              historyStore.listQueuedMessages(workspaceId)
            );
            yield* broadcast({ type: "queue.updated", workspaceId, messages });
          });

        const timelineFor = (workspaceId: string): AcpContextTimeline => {
          const existing = timelines.get(workspaceId);
          if (existing !== undefined) {
            return existing;
          }
          const timeline = new AcpContextTimeline({ compactionUsageIsStale });
          timelines.set(workspaceId, timeline);
          return timeline;
        };

        /** Emits `workspace.usage` when the coalesced usage actually changed. */
        const applyUsage = (
          workspaceId: string,
          usage: AcpContextUsage | null
        ): Effect.Effect<void> =>
          usage === null
            ? Effect.void
            : broadcast(toUsageEvent(workspaceId, usage));

        /** Publishes live `workspace.config` and mirrors it into the cache. */
        const applyConfigOptions = (
          workspaceId: string,
          configOptions: readonly ConfigOptionDto[]
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            configByWorkspace.set(workspaceId, configOptions);
            yield* broadcast({
              type: "workspace.config",
              workspaceId,
              configOptions,
              selected: selectedFromConfigOptions(configOptions),
            });
          });

        /**
         * Persists the model/thinking parts of a selection (mode stays
         * runtime-only). Config ids use the canonical spellings; the store
         * maps `thought_level` aliases as well.
         */
        const persistSelection = (
          workspaceId: string,
          selected: ReturnType<typeof selectedFromConfigOptions>
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            if (selected.modelId !== undefined) {
              yield* Effect.orDie(
                historyStore.setWorkspaceConfigPref({
                  workspaceId,
                  configId: "model",
                  value: selected.modelId,
                })
              );
            }
            if (selected.thinkingLevel !== undefined) {
              yield* Effect.orDie(
                historyStore.setWorkspaceConfigPref({
                  workspaceId,
                  configId: "thinking",
                  value: selected.thinkingLevel,
                })
              );
            }
          });

        /**
         * Subscribe replay: live options when a session is open, otherwise the
         * saved SQLite preferences with an empty option list so the composer
         * can render its graceful placeholder state.
         */
        const emitWorkspaceConfigSnapshot = (
          workspaceId: string
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const live = configByWorkspace.get(workspaceId);
            if (live !== undefined) {
              yield* applyConfigOptions(workspaceId, live);
              return;
            }
            const prefs = yield* Effect.orDie(
              historyStore.getWorkspaceConfig(workspaceId)
            );
            yield* broadcast({
              type: "workspace.config",
              workspaceId,
              configOptions: [],
              selected: {
                ...(prefs?.modelId != null ? { modelId: prefs.modelId } : {}),
                ...(prefs?.thinkingLevel != null
                  ? { thinkingLevel: prefs.thinkingLevel }
                  : {}),
              },
            });
          });

        const emitUsageSnapshot = (workspaceId: string): Effect.Effect<void> =>
          applyUsage(workspaceId, timelineFor(workspaceId).snapshot());

        /**
         * Publishes the config options of a freshly opened session, applying
         * persisted model/thinking preferences through
         * `session/set_config_option` first so the published selection is the
         * harness-confirmed one.
         */
        const applySessionConfigOptions = (
          workspaceId: string,
          session: AcpSessionStarted,
          connection: AcpConnection
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            let options = session.configOptions;
            if (options.length === 0) {
              yield* emitWorkspaceConfigSnapshot(workspaceId);
              return;
            }
            const prefs = yield* Effect.orDie(
              historyStore.getWorkspaceConfig(workspaceId)
            );
            if (prefs !== null) {
              const selected = selectedFromConfigOptions(options);
              const pending: { configId: string; value: string }[] = [];
              if (
                prefs.modelId !== null &&
                selected.modelId !== prefs.modelId
              ) {
                const modelOption = options.find((o) => o.id === "model");
                if (modelOption !== undefined) {
                  pending.push({
                    configId: modelOption.id,
                    value: prefs.modelId,
                  });
                }
              }
              if (
                prefs.thinkingLevel !== null &&
                selected.thinkingLevel !== prefs.thinkingLevel
              ) {
                const thinkingOption = options.find((o) =>
                  isThinkingConfigId(o.id)
                );
                if (thinkingOption !== undefined) {
                  pending.push({
                    configId: thinkingOption.id,
                    value: prefs.thinkingLevel,
                  });
                }
              }
              for (const target of pending) {
                const updated = yield* connection
                  .setConfigOption(target.configId, target.value)
                  .pipe(
                    Effect.catch(() =>
                      Effect.succeed<readonly ConfigOptionDto[]>([])
                    )
                  );
                options =
                  updated.length > 0
                    ? updated
                    : withConfigValue(options, target.configId, target.value);
              }
            }
            yield* applyConfigOptions(workspaceId, options);
          });

        /** Harness-driven config change (`config_option_update` notification). */
        const handleConfigOptionUpdate = (
          workspaceId: string,
          update: AcpUpdateFrame
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            let next: readonly ConfigOptionDto[] | null = null;
            if (Array.isArray(update.configOptions)) {
              const refreshed = normalizeConfigOptions(update.configOptions);
              if (refreshed.length > 0) {
                next = refreshed;
              }
            } else if (
              typeof update.configId === "string" &&
              update.configId.length > 0 &&
              typeof update.value === "string" &&
              update.value.length > 0
            ) {
              const current = configByWorkspace.get(workspaceId);
              if (current !== undefined) {
                next = withConfigValue(current, update.configId, update.value);
              }
            }
            if (next === null) {
              return;
            }
            yield* applyConfigOptions(workspaceId, next);
            // Harness-side changes keep the SQLite preferences in sync; echo
            // updates from our own set_config_option calls are idempotent.
            yield* Effect.orDie(
              persistSelection(workspaceId, selectedFromConfigOptions(next))
            );
          });

        /**
         * Settles an `absorbCompaction` (`/compact`) turn into exactly one
         * durable notice block: success info, cancelled warning, or failure
         * error. Raw compaction chunks were suppressed during the turn.
         */
        const writeCompactionNotice = (
          workspaceId: string,
          active: ActiveTurn,
          status: "completed" | "interrupted" | "cancelled" | "error"
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            if (active.compactionNoticeWritten) {
              return;
            }
            active.compactionNoticeWritten = true;
            const payload: BlockPayloadNotice =
              status === "completed"
                ? { kind: "notice", tone: "info", label: "Context compacted" }
                : status === "cancelled"
                  ? {
                      kind: "notice",
                      tone: "warning",
                      label: "Context compaction skipped",
                      detail: "Cancelled before completion",
                    }
                  : {
                      kind: "notice",
                      tone: "error",
                      label: "Context compaction failed",
                      detail: active.compactionError ?? "Turn failed",
                    };
            const written = yield* Effect.orDie(
              historyStore.appendSettledBlock({
                workspaceId,
                turnId: active.turnId,
                kind: "notice",
                payload,
              })
            );
            yield* broadcast({
              type: "acp.update",
              workspaceId,
              turnId: active.turnId,
              seq: written.seq,
              blockId: written.blockId,
              payload,
              settled: true,
            });
          });

        const emitInterruptedSummary = (): Effect.Effect<void> =>
          Effect.gen(function* () {
            const workspaces = yield* Effect.orDie(
              historyStore.listInterruptedWorkspaces()
            );
            if (workspaces.length > 0) {
              console.log(
                "[chat-hub] interrupted.summary",
                workspaces.map((w) => w.workspaceId)
              );
            }
            yield* broadcast({ type: "interrupted.summary", workspaces });
            for (const workspace of workspaces) {
              yield* broadcast({
                type: "workspace.status",
                workspaceId: workspace.workspaceId,
                status: "interrupted",
              });
            }
          });

        const signalUnwind = (
          workspaceId: string,
          turnId: string
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const unwind = unwinds.get(turnId);
            if (unwind !== undefined) {
              unwinds.delete(turnId);
              yield* Deferred.succeed(unwind, undefined).pipe(Effect.asVoid);
            }
            if (unwindingByWorkspace.get(workspaceId) === turnId) {
              unwindingByWorkspace.delete(workspaceId);
            }
          });

        const endTurn = (
          workspaceId: string,
          turnId: string,
          status: "completed" | "interrupted" | "cancelled" | "error"
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* () {
            const active = activeTurns.get(workspaceId);
            if (active !== undefined) {
              for (const open of active.openBlocks.values()) {
                yield* Effect.orDie(historyStore.settleBlock(open.blockId));
              }
              if (active.absorbCompaction) {
                const outcome =
                  status === "completed"
                    ? ("completed" as const)
                    : status === "error"
                      ? ("failed" as const)
                      : ("cancelled" as const);
                yield* applyUsage(
                  workspaceId,
                  timelineFor(workspaceId).endCompaction(outcome)
                );
                yield* writeCompactionNotice(workspaceId, active, status);
              }
            }
            for (const [permId, entry] of pendingPermissions.entries()) {
              if (entry.workspaceId === workspaceId && !entry.claimed) {
                entry.claimed = true;
                pendingPermissions.delete(permId);
                yield* Deferred.succeed(entry.deferred, {
                  outcome: { outcome: "cancelled" },
                });
              }
            }
            yield* Effect.orDie(historyStore.completeTurn(turnId, status));
            const transcript = active?.transcript ?? "";
            const missionStep = active?.missionStep;
            activeTurns.delete(workspaceId);
            console.log("[chat-hub] turn.end", { workspaceId, turnId, status });
            yield* broadcast({
              type: "turn.end",
              workspaceId,
              turnId,
              seq: 0,
              status,
              timestamp: Date.now(),
            });
            yield* broadcast({
              type: "workspace.status",
              workspaceId,
              status: "idle",
            });
            if (status !== "completed") {
              if (pendingReviews.delete(workspaceId)) {
                yield* Effect.orDie(
                  historyStore.updateMissionRow({
                    phase: "build",
                    workspaceId,
                  })
                );
              }
              return;
            }
            if (pendingReviews.delete(workspaceId)) {
              const row = yield* Effect.orDie(
                historyStore.getWorkspaceRow(workspaceId)
              );
              const project =
                row === null
                  ? null
                  : yield* Effect.orDie(
                      historyStore.getProjectById(row.projectId)
                    );
              if (row !== null && project !== null) {
                yield* Effect.ignore(launchReviewTurn(row, project));
                return;
              }
            }
            // A Mission review turn owns what happens next: advance to
            // In Review, or loop the findings back into a build turn.
            if (missionStep === "review") {
              yield* finishReviewTurn(workspaceId, transcript);
              return;
            }
            // Auto-drain: the next queued follow-up becomes the next turn.
            // Cancelled / interrupted / errored turns leave the queue paused.
            const head = yield* Effect.orDie(
              historyStore.takeQueuedMessage(workspaceId)
            );
            if (head === null) {
              return;
            }
            yield* emitQueueUpdated(workspaceId);
            yield* Effect.forkIn(hubScope)(startTurn(workspaceId, head.text));
          });

        const runTurn = (
          workspaceId: string,
          turnId: string,
          text: string,
          turnOptions?: { readonly suppressHandoff?: boolean | undefined }
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.matchEffect(
            Effect.gen(function* () {
              // A prior turn's `session/prompt` may still be unwinding on a
              // reused harness (cancel + immediate re-send): wait for it,
              // recycling the connection when it misses the timeout, so the
              // new prompt never interleaves with the old one.
              const priorTurnId = unwindingByWorkspace.get(workspaceId);
              if (priorTurnId !== undefined && priorTurnId !== turnId) {
                const unwound = yield* awaitUnwindTurn(priorTurnId);
                if (!unwound) {
                  yield* recycleConnection(workspaceId);
                }
              }
              const connection = yield* getOrCreateConnection(workspaceId);
              const alreadyOpened = initializedSessions.has(workspaceId);
              const session = yield* connection.ensureSession();
              yield* Effect.orDie(
                historyStore.setTurnHarnessSession({
                  turnId,
                  harnessId: HARNESS_ID,
                  harnessSessionId: session.sessionId,
                })
              );

              const activeTurn = activeTurns.get(workspaceId);
              if (activeTurn !== undefined && activeTurn.absorbCompaction) {
                // From here on, compaction-time `usage_update` frames are
                // suspect (dropped entirely when the dialect marks them stale).
                timelineFor(workspaceId).beginCompaction();
              }

              let promptText = text;
              if (!alreadyOpened) {
                initializedSessions.add(workspaceId);
                yield* Effect.orDie(
                  historyStore.setWorkspaceSession({
                    workspaceId,
                    harnessId: HARNESS_ID,
                    harnessSessionId: session.sessionId,
                  })
                );
                // Publish live configOptions, applying persisted preferences
                // via `session/set_config_option` before the prompt runs.
                yield* applySessionConfigOptions(
                  workspaceId,
                  session,
                  connection
                );
                console.log("[chat-hub] session.opened", {
                  workspaceId,
                  kind: session.kind,
                  sessionId: session.sessionId,
                  cwd: session.cwd,
                  replacedPreviousSession:
                    session.kind === "new"
                      ? session.replacedPreviousSession
                      : false,
                  ...(session.kind === "new" && session.restoreError
                    ? { restoreError: session.restoreError }
                    : {}),
                });
                if (
                  session.kind === "new" &&
                  turnOptions?.suppressHandoff !== true
                ) {
                  const handoff = yield* Effect.orDie(
                    historyStore.buildHandoffSummary(workspaceId, turnId)
                  );
                  if (handoff !== null) {
                    console.log("[chat-hub] handoff_injected", {
                      workspaceId,
                      turnId,
                      handoffLength: handoff.length,
                    });
                    promptText = `Previous conversation context (restored after harness session reset):\n${handoff}\n\nCurrent user message:\n${text}`;
                  }
                }
              }

              if (unwinds.get(turnId) === undefined) {
                // Turn settled (or its connection was recycled) before the
                // prompt even started.
                return yield* new ChatHubError({
                  message: "turn settled before prompt started",
                });
              }
              unwindingByWorkspace.set(workspaceId, turnId);
              return yield* connection.prompt(promptText);
            }),
            {
              onFailure: (error: ChatHubError | AcpConnectionError) =>
                Effect.gen(function* () {
                  yield* signalUnwind(workspaceId, turnId);
                  console.error("[chat-hub] runTurn failed", {
                    workspaceId,
                    turnId,
                    error: error.message,
                  });
                  const stillActive = activeTurns.get(workspaceId);
                  if (
                    stillActive !== undefined &&
                    stillActive.turnId === turnId
                  ) {
                    if (
                      stillActive.absorbCompaction &&
                      stillActive.compactionError === undefined
                    ) {
                      stillActive.compactionError = error.message;
                    }
                    yield* broadcast({
                      type: "server.error",
                      workspaceId,
                      message: error.message,
                    });
                    yield* endTurn(workspaceId, turnId, "error");
                  }
                  // The connection is in an unknown state after a failed
                  // prompt: drop it so the next turn spawns a fresh harness.
                  yield* recycleConnection(workspaceId);
                }),
              onSuccess: (result) =>
                Effect.gen(function* () {
                  yield* signalUnwind(workspaceId, turnId);
                  const stillActive = activeTurns.get(workspaceId);
                  if (
                    stillActive === undefined ||
                    stillActive.turnId !== turnId
                  ) {
                    // Cancelled before the harness unwound: turn already
                    // recorded as cancelled, never overwritten to completed.
                    return;
                  }
                  yield* endTurn(
                    workspaceId,
                    turnId,
                    result.stopReason === "cancelled"
                      ? "cancelled"
                      : "completed"
                  );
                }),
            }
          );

        const startTurn = (
          workspaceId: string,
          text: string,
          turnOptions?: {
            readonly missionStep?: "review" | undefined;
            /** Mission lifecycle turns must not inherit build conversation. */
            readonly suppressHandoff?: boolean | undefined;
          }
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* () {
            if (activeTurns.has(workspaceId)) {
              yield* broadcast({
                type: "server.error",
                workspaceId,
                message: "workspace already has an active turn",
              });
              return;
            }
            const created = yield* Effect.orDie(
              historyStore.createTurn(workspaceId, text)
            );
            // Register the unwind signal before the turn becomes visible so a
            // cancel racing the prompt start still gets a watchdog target.
            const unwind = yield* Deferred.make<void>();
            unwinds.set(created.turnId, unwind);
            console.log("[chat-hub] chat.send", {
              workspaceId,
              turnId: created.turnId,
              seq: created.turnSeq,
            });
            activeTurns.set(workspaceId, {
              turnId: created.turnId,
              transcript: "",
              ...(turnOptions?.missionStep === undefined
                ? {}
                : { missionStep: turnOptions.missionStep }),
              cancelRequested: false,
              absorbCompaction: isCompactionRequest(text),
              compactionNoticeWritten: false,
              openBlocks: new Map(),
              toolCalls: new Map(),
            });
            yield* broadcast({
              type: "turn.ack",
              workspaceId,
              turnId: created.turnId,
              seq: created.turnSeq,
              userBlockId: created.userBlockId,
              timestamp: created.createdAt,
              userText: text,
            });
            yield* broadcast({
              type: "workspace.status",
              workspaceId,
              status: "streaming",
            });
            yield* Effect.forkIn(hubScope)(
              runTurn(workspaceId, created.turnId, text, turnOptions)
            );
          });

        /**
         * Raced against the unwind deferred of a specific turn: resolves
         * `true` when that turn's prompt unwound in time, `false` once the
         * timeout elapsed. Watching by turnId keeps a stale watchdog from
         * resolving against a replacement turn's unwind.
         */
        const awaitUnwindTurn = (turnId: string): Effect.Effect<boolean> =>
          Effect.gen(function* () {
            const unwind = unwinds.get(turnId);
            if (unwind === undefined) {
              return true;
            }
            return yield* Effect.race(
              Effect.as(Deferred.await(unwind), true),
              Effect.as(
                Effect.sleep(Duration.millis(cancelUnwindTimeoutMs)),
                false
              )
            );
          });

        /**
         * Graceful cancel: notify the agent (`session/cancel` notification,
         * subprocess stays alive), settle the turn as `cancelled`, and fork a
         * watchdog that recycles the harness if `session/prompt` never
         * unwinds. Returns the cancelled turn's id, or null when the
         * workspace had no cancellable turn.
         */
        const requestCancel = (
          workspaceId: string
        ): Effect.Effect<
          string | null,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.gen(function* () {
            const active = activeTurns.get(workspaceId);
            if (active === undefined || active.cancelRequested) {
              return null;
            }
            active.cancelRequested = true;
            const connection = connections.get(workspaceId);
            if (connection !== undefined) {
              yield* Effect.ignore(connection.cancel());
            }
            console.log("[chat-hub] chat.cancel", {
              workspaceId,
              turnId: active.turnId,
            });
            yield* endTurn(workspaceId, active.turnId, "cancelled");
            // The watchdog watches only this turn's unwind, so a replacement
            // turn's prompt can never be cut short by it.
            yield* Effect.forkIn(hubScope)(
              Effect.gen(function* () {
                const unwound = yield* awaitUnwindTurn(active.turnId);
                if (!unwound) {
                  yield* recycleConnection(workspaceId);
                }
              })
            );
            return active.turnId;
          });

        // -----------------------------------------------------------------
        // Mission lifecycle: Plan delegates over authenticated `/mcp`, the
        // Approve to Build gate pauses before building, review runs in a
        // fresh zero-history session, and merge/archive stay deterministic.
        // -----------------------------------------------------------------

        /** Re-provides the spawner so mission helpers stay env-free. */
        const withSpawner = <A, E>(
          effect: Effect.Effect<A, E, ChildProcessSpawner.ChildProcessSpawner>
        ): Effect.Effect<A, E> =>
          effect.pipe(
            Effect.provideService(
              ChildProcessSpawner.ChildProcessSpawner,
              spawner
            )
          );

        const broadcastProjectsChanged = (
          projectId: string,
          reason: MissionChangeReason,
          workspaceId?: string
        ): Effect.Effect<void> =>
          broadcast({
            type: "projects.changed",
            projectId,
            reason,
            ...(workspaceId === undefined ? {} : { workspaceId }),
          });

        const requireWorkspaceRow = (
          workspaceId: string
        ): Effect.Effect<WorkspaceRowDto, MissionError> =>
          Effect.gen(function* () {
            const row = yield* Effect.orDie(
              historyStore.getWorkspaceRow(workspaceId)
            );
            if (row === null) {
              return yield* missionError(
                "unknown_workspace",
                `unknown workspace: ${workspaceId}`
              );
            }
            return row;
          });

        const requireProject = (
          row: WorkspaceRowDto
        ): Effect.Effect<ProjectRow, MissionError> =>
          Effect.gen(function* () {
            const project = yield* Effect.orDie(
              historyStore.getProjectById(row.projectId)
            );
            if (project === null) {
              return yield* missionError(
                "unknown_workspace",
                `unknown project: ${row.projectId}`
              );
            }
            return project;
          });

        const requireMission = (
          workspaceId: string
        ): Effect.Effect<WorkspaceRowDto, MissionError> =>
          Effect.gen(function* () {
            const row = yield* requireWorkspaceRow(workspaceId);
            if (row.kind !== "mission") {
              return yield* missionError(
                "wrong_workspace_kind",
                `${workspaceId} is not a Mission`
              );
            }
            if (row.status === "archived") {
              return yield* missionError(
                "mission_archived",
                `${workspaceId} is archived`
              );
            }
            return row;
          });

        /** Prompt framing for one Mission row (never null for missions). */
        const missionPromptContext = (
          row: WorkspaceRowDto,
          baseBranch: string
        ): MissionPromptContext => ({
          baseBranch,
          branchName: row.branch,
          goal: row.goal ?? row.name,
          name: row.name,
          specSummary: row.specSummary,
          worktreePath: row.worktreePath,
        });

        const applyMissionUpdate = (
          input: Parameters<typeof historyStore.updateMissionRow>[0]
        ): Effect.Effect<WorkspaceRowDto, MissionError> =>
          Effect.gen(function* () {
            const updated = yield* Effect.orDie(
              historyStore.updateMissionRow(input)
            );
            if (updated === null) {
              return yield* missionError(
                "unknown_mission",
                `unknown mission: ${input.workspaceId}`
              );
            }
            return updated;
          });

        const startMissionTurn = (
          workspaceId: string,
          prompt: string
        ): Effect.Effect<void> =>
          Effect.forkIn(hubScope)(
            withSpawner(startTurn(workspaceId, prompt))
          ).pipe(Effect.asVoid);

        /** Branch name for a Mission rename request, normalized to `sakti/*`. */
        const toMissionBranch = (candidate: string): string => {
          const trimmed = candidate.trim();
          const withoutPrefix = trimmed.startsWith("sakti/")
            ? trimmed.slice("sakti/".length)
            : trimmed;
          const slug = withoutPrefix
            .toLowerCase()
            .replace(/[^a-z0-9]+/gu, "-")
            .replace(/^-+|-+$/gu, "")
            .slice(0, 48);
          return `sakti/${slug.length > 0 ? slug : "mission"}`;
        };

        const missionWorkspaceId = (
          projectId: string,
          slug: string,
          rows: readonly WorkspaceRowDto[]
        ): string => {
          const base = `${projectId}:${slug}`;
          let candidate = base;
          let suffix = 1;
          while (rows.some((row) => row.id === candidate)) {
            suffix += 1;
            candidate = `${base}-${suffix}`;
          }
          return candidate;
        };

        /**
         * Plan → Mission: validates git HEAD, allocates a managed worktree,
         * persists the Mission (`todo`/`specify`), then immediately starts the
         * `specify` turn in parallel so delegation is not serialized.
         */
        const createMission = (
          planWorkspaceId: string,
          input: CreateMissionInput
        ): Effect.Effect<WorkspaceRowDto, MissionError> =>
          Effect.gen(function* () {
            const plan = yield* requireWorkspaceRow(planWorkspaceId);
            if (plan.kind !== "plan") {
              return yield* missionError(
                "wrong_workspace_kind",
                "create_mission is only available to a Plan workspace"
              );
            }
            const project = yield* requireProject(plan);
            const rows = yield* Effect.orDie(
              historyStore.listProjectWorkspaces(project.id)
            );
            const missions = rows.filter((row) => row.kind === "mission");
            const created = createMissionWorktree({
              baseBranch: project.defaultBranch,
              missionName: input.name,
              projectId: project.id,
              projectRootPath: project.rootPath,
              takenBranches: missions
                .map((row) => row.branch)
                .filter((branch): branch is string => branch !== null),
              takenSlugs: missions.map((row) =>
                row.id.split(":").slice(1).join(":")
              ),
              worktreesRoot: options.worktreesRoot,
            });
            if (!created.ok) {
              const code =
                created.reason === "not_git_repo" ||
                created.reason === "no_head"
                  ? "not_a_git_repository"
                  : "worktree_creation_failed";
              return yield* missionError(code, created.message);
            }

            const workspaceId = missionWorkspaceId(
              project.id,
              created.slug,
              rows
            );
            const createInput: MissionRowCreate = {
              baseBranch: created.baseBranch,
              branch: created.branch,
              goal: input.goal,
              name: input.name,
              phase: "specify",
              projectId: project.id,
              status: "todo",
              workspaceId,
              worktreePath: created.worktreePath,
            };
            const row = yield* Effect.orDie(
              historyStore.createMissionRow(createInput)
            );
            yield* broadcastProjectsChanged(
              project.id,
              "mission_created",
              workspaceId
            );
            yield* startMissionTurn(
              workspaceId,
              buildSpecifyPrompt(missionPromptContext(row, created.baseBranch))
            );
            return row;
          });

        /** Fresh, zero-history review session: only spec + diff + worktree. */
        const launchReviewTurn = (
          row: WorkspaceRowDto,
          project: ProjectRow
        ): Effect.Effect<void, MissionError> =>
          Effect.gen(function* () {
            const baseBranch =
              row.baseBranch ?? project.defaultBranch ?? "main";
            const diff =
              row.worktreePath === null
                ? ""
                : readRangeDiff(row.worktreePath, baseBranch, "HEAD");
            const prompt = buildReviewPrompt({
              diff,
              maxRounds: MAX_REVIEW_ROUNDS,
              round: row.reviewRound + 1,
              specSummary: row.specSummary,
              worktreePath: row.worktreePath,
            });
            // Drop the warm build subprocess and its stored session so the
            // reviewer cannot inherit the builder's assumptions.
            yield* recycleConnection(row.id);
            yield* Effect.orDie(
              historyStore.setWorkspaceSession({
                harnessId: HARNESS_ID,
                harnessSessionId: null,
                workspaceId: row.id,
              })
            );
            yield* Effect.forkIn(hubScope)(
              withSpawner(
                startTurn(row.id, prompt, {
                  missionStep: "review",
                  suppressHandoff: true,
                })
              )
            ).pipe(Effect.asVoid);
          });

        /**
         * Mission → build (`specSummary`) or → review. `build` only records the
         * spec and opens the Approve to Build gate; `review` starts the fresh
         * adversarial session immediately.
         */
        const transitionMission = (
          workspaceId: string,
          input: TransitionMissionInput
        ): Effect.Effect<WorkspaceRowDto, MissionError> =>
          Effect.gen(function* () {
            const row = yield* requireMission(workspaceId);
            if (row.status === "done") {
              return yield* missionError(
                "invalid_transition",
                "this Mission is already done"
              );
            }
            const project = yield* requireProject(row);

            if (input.to === "build") {
              if (row.phase !== "specify") {
                return yield* missionError(
                  "invalid_transition",
                  `Mission is already in ${row.phase}`
                );
              }
              if (row.pendingApproval !== null) {
                return yield* missionError(
                  "invalid_transition",
                  "Mission is already awaiting Approve to Build"
                );
              }
              const specSummary =
                input.specSummary?.trim() ??
                (row.specSummary === null ? "" : row.specSummary);
              if (specSummary.length === 0) {
                return yield* missionError(
                  "invalid_input",
                  'transition_mission({ to: "build" }) requires specSummary'
                );
              }
              let branch = row.branch;
              if (input.branchName !== undefined) {
                const next = toMissionBranch(input.branchName);
                const renamed = renameMissionBranch({
                  from: row.branch,
                  to: next,
                  worktreePath: row.worktreePath ?? project.rootPath,
                });
                if (!renamed.ok) {
                  return yield* missionError(
                    "worktree_creation_failed",
                    renamed.message ?? "branch rename failed"
                  );
                }
                branch = next;
              }
              const approval: MissionApprovalDto = {
                branchName: branch,
                kind: "approve_build",
                requestedAt: new Date().toISOString(),
                specSummary,
              };
              const updated = yield* applyMissionUpdate({
                branch,
                pendingApproval: approval,
                specSummary,
                workspaceId,
              });
              yield* broadcastProjectsChanged(
                updated.projectId,
                "mission_updated",
                workspaceId
              );
              return updated;
            }

            if (row.phase !== "build") {
              return yield* missionError(
                "invalid_transition",
                `transition_mission({ to: "review" }) requires the build phase (currently ${row.phase})`
              );
            }
            const reviewing = yield* applyMissionUpdate({
              phase: "review",
              workspaceId,
            });
            yield* broadcastProjectsChanged(
              reviewing.projectId,
              "mission_updated",
              workspaceId
            );
            if (activeTurns.has(workspaceId)) {
              pendingReviews.add(workspaceId);
            } else {
              yield* launchReviewTurn(reviewing, project);
            }
            return reviewing;
          });

        /**
         * Runs after a review turn settles: a clean pass advances to
         * **In Review**, findings loop back into `build` (bounded to
         * `MAX_REVIEW_ROUNDS`), and a capped Mission is handed to the user.
         */
        const finishReviewTurn = (
          workspaceId: string,
          transcript: string
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const row = yield* Effect.orDie(
              historyStore.getWorkspaceRow(workspaceId)
            );
            if (row === null || row.kind !== "mission") {
              return;
            }
            const project = yield* Effect.orDie(
              historyStore.getProjectById(row.projectId)
            );
            const baseBranch =
              row.baseBranch ?? project?.defaultBranch ?? "main";
            const round = row.reviewRound + 1;
            const verdict = parseReviewVerdict(transcript);
            const findings = extractReviewFindings(transcript);
            console.log("[chat-hub] mission.review", {
              verdict,
              round,
              workspaceId,
            });

            if (verdict === "pass" || round >= MAX_REVIEW_ROUNDS) {
              const updated = yield* Effect.orDie(
                historyStore.updateMissionRow({
                  pendingApproval: null,
                  phase: "review",
                  reviewRound: round,
                  status: "in_review",
                  workspaceId,
                })
              );
              yield* broadcastProjectsChanged(
                row.projectId,
                "mission_updated",
                workspaceId
              );
              yield* broadcast({
                type: "workspace.status",
                workspaceId,
                status: "idle",
              });
              if (updated === null) {
                return;
              }
              return;
            }

            const updated = yield* Effect.orDie(
              historyStore.updateMissionRow({
                phase: "build",
                reviewRound: round,
                workspaceId,
              })
            );
            yield* broadcastProjectsChanged(
              row.projectId,
              "mission_updated",
              workspaceId
            );
            if (updated === null) {
              return;
            }
            yield* startMissionTurn(
              workspaceId,
              buildBuildPrompt(
                missionPromptContext(updated, baseBranch),
                findings
              )
            );
          });

        /** Approve to Build: clears the gate and launches the build turn. */
        const approveBuild = (
          workspaceId: string
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* () {
            const row = yield* requireMission(workspaceId);
            const approval = row.pendingApproval;
            if (approval === null) {
              return yield* missionError(
                "invalid_transition",
                "this Mission is not waiting for Approve to Build"
              );
            }
            const project = yield* requireProject(row);
            const updated = yield* applyMissionUpdate({
              pendingApproval: null,
              phase: "build",
              specSummary: approval.specSummary,
              status: "in_progress",
              workspaceId,
            });
            yield* broadcastProjectsChanged(
              updated.projectId,
              "mission_updated",
              workspaceId
            );
            const baseBranch =
              updated.baseBranch ?? project.defaultBranch ?? "main";
            yield* startMissionTurn(
              workspaceId,
              buildBuildPrompt(missionPromptContext(updated, baseBranch))
            );
            return { mission: updated };
          });

        /**
         * In Review → Done. A clean `git merge --no-ff` removes the worktree;
         * a conflict leaves `main` pristine (`merge --abort` already ran),
         * keeps the Mission `in_review`, and starts one recovery turn inside
         * the worktree before the user retries.
         */
        const completeMerge = (
          workspaceId: string
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* () {
            const row = yield* requireMission(workspaceId);
            if (row.status !== "in_review") {
              return yield* missionError(
                "invalid_transition",
                "only an In Review Mission can be merged"
              );
            }
            if (row.branch === null) {
              return yield* missionError(
                "merge_failed",
                "this Mission has no branch to merge"
              );
            }
            const project = yield* requireProject(row);
            const merged = mergeMissionBranch({
              branch: row.branch,
              projectRootPath: project.rootPath,
            });

            if (merged.ok) {
              if (row.worktreePath !== null) {
                archiveMissionWorktree({
                  projectRootPath: project.rootPath,
                  worktreePath: row.worktreePath,
                });
              }
              yield* scriptRunner.killWorkspace(workspaceId);
              const updated = yield* applyMissionUpdate({
                pendingApproval: null,
                phase: "done",
                status: "done",
                worktreePath: null,
                workspaceId,
              });
              yield* broadcastProjectsChanged(
                updated.projectId,
                "mission_merged",
                workspaceId
              );
              return { mission: updated };
            }

            const conflict: MissionConflictDto = {
              conflicts: merged.conflicts,
              message: merged.message,
            };
            // `main` is pristine again; stay in review so the retry is safe.
            const updated = yield* applyMissionUpdate({
              phase: "review",
              status: "in_review",
              workspaceId,
            });
            yield* broadcastProjectsChanged(
              updated.projectId,
              "mission_updated",
              workspaceId
            );
            yield* broadcast({
              message: conflict.message,
              type: "server.error",
              workspaceId,
            });
            if (row.worktreePath !== null) {
              yield* startMissionTurn(
                workspaceId,
                buildConflictRecoveryPrompt({
                  baseBranch: row.baseBranch ?? project.defaultBranch ?? "main",
                  branchName: row.branch,
                  conflicts: conflict.conflicts,
                  worktreePath: row.worktreePath,
                })
              );
            }
            return { conflict, mission: updated };
          });

        /** Mark Done without merging (external-PR workflow); keeps worktree. */
        const markDone = (
          workspaceId: string
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* () {
            const row = yield* requireMission(workspaceId);
            const updated = yield* applyMissionUpdate({
              pendingApproval: null,
              phase: "done",
              status: "done",
              workspaceId,
            });
            yield* broadcastProjectsChanged(
              updated.projectId,
              "mission_updated",
              workspaceId
            );
            return { mission: updated };
          });

        /** Archive: frees worktree disk, keeps branch ref + transcript. */
        const archiveMission = (
          workspaceId: string
        ): Effect.Effect<MissionActionOutcome, MissionError> =>
          Effect.gen(function* () {
            const row = yield* requireMission(workspaceId);
            const project = yield* requireProject(row);
            yield* scriptRunner.killWorkspace(workspaceId);
            if (row.worktreePath !== null) {
              archiveMissionWorktree({
                projectRootPath: project.rootPath,
                worktreePath: row.worktreePath,
              });
            }
            const updated = yield* applyMissionUpdate({
              pendingApproval: null,
              status: "archived",
              worktreePath: null,
              workspaceId,
            });
            yield* broadcastProjectsChanged(
              updated.projectId,
              "mission_archived",
              workspaceId
            );
            return { mission: updated };
          });

        const missionAction = (
          workspaceId: string,
          action: MissionAction
        ): Effect.Effect<MissionActionOutcome, MissionError> => {
          switch (action) {
            case "approve_build":
              return approveBuild(workspaceId);
            case "complete_merge":
              return completeMerge(workspaceId);
            case "mark_done":
              return markDone(workspaceId);
            case "archive":
              return archiveMission(workspaceId);
          }
        };

        const missionTools: MissionToolExecutor = {
          createMission,
          getMission: (workspaceId, missionId) =>
            Effect.gen(function* () {
              yield* requireWorkspaceRow(workspaceId);
              const row = yield* Effect.orDie(
                historyStore.getWorkspaceRow(missionId)
              );
              return row !== null && row.kind === "mission" ? row : null;
            }),
          listMissions: (planWorkspaceId) =>
            Effect.gen(function* () {
              const plan = yield* requireWorkspaceRow(planWorkspaceId);
              return yield* Effect.orDie(
                historyStore.listProjectWorkspaces(plan.projectId)
              ).pipe(
                Effect.map((rows) =>
                  rows.filter((row) => row.kind === "mission")
                )
              );
            }),
          transitionMission,
        };

        const handleCommand = (
          command: ClientCommand
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > => {
          switch (command.type) {
            case "chat.send": {
              return startTurn(command.workspaceId, command.text);
            }
            case "chat.queue": {
              return Effect.gen(function* () {
                if (!activeTurns.has(command.workspaceId)) {
                  // Idle workspace: leaving the message in the durable queue
                  // would strand it until some later turn, so run it now.
                  yield* startTurn(command.workspaceId, command.text);
                  return;
                }
                yield* Effect.orDie(
                  historyStore.enqueueQueuedMessage({
                    workspaceId: command.workspaceId,
                    text: command.text,
                  })
                );
                yield* emitQueueUpdated(command.workspaceId);
              });
            }
            case "chat.steer": {
              return Effect.gen(function* () {
                // Pop the steered message first so a concurrent auto-drain
                // cannot double-take it, then gracefully cancel the live turn
                // and run the steered text once that turn's prompt unwound.
                const steered = yield* Effect.orDie(
                  historyStore.takeQueuedMessage(
                    command.workspaceId,
                    command.messageId
                  )
                );
                yield* emitQueueUpdated(command.workspaceId);
                if (steered === null) {
                  return;
                }
                const cancelledTurnId = yield* requestCancel(
                  command.workspaceId
                );
                if (cancelledTurnId !== null) {
                  const unwound = yield* awaitUnwindTurn(cancelledTurnId);
                  if (!unwound) {
                    // Hung prompt: recycle so the steered turn gets a fresh,
                    // responsive harness instead of queueing behind it.
                    yield* recycleConnection(command.workspaceId);
                  }
                }
                yield* startTurn(command.workspaceId, steered.text);
              });
            }
            case "chat.queueEdit": {
              return Effect.gen(function* () {
                const workspaceId = yield* Effect.orDie(
                  historyStore.editQueuedMessage({
                    messageId: command.messageId,
                    text: command.text,
                  })
                );
                if (workspaceId === null) {
                  return;
                }
                yield* emitQueueUpdated(workspaceId);
              });
            }
            case "chat.queueDelete": {
              return Effect.gen(function* () {
                const workspaceId = yield* Effect.orDie(
                  historyStore.deleteQueuedMessage(command.messageId)
                );
                if (workspaceId === null) {
                  return;
                }
                yield* emitQueueUpdated(workspaceId);
              });
            }
            case "workspace.resume": {
              return Effect.gen(function* () {
                const interrupted = yield* Effect.orDie(
                  historyStore.listInterruptedWorkspaces()
                );
                const targets =
                  command.workspaceIds === undefined
                    ? interrupted
                    : interrupted.filter((w) =>
                        command.workspaceIds?.includes(w.workspaceId)
                      );
                console.log(
                  "[chat-hub] workspace.resume",
                  targets.map((w) => w.workspaceId)
                );
                yield* Effect.forEach(
                  targets,
                  (info) =>
                    Effect.gen(function* () {
                      if (activeTurns.has(info.workspaceId)) {
                        return;
                      }
                      yield* startTurn(
                        info.workspaceId,
                        buildContinuationPrompt(info)
                      );
                    }),
                  { concurrency: "unbounded", discard: true }
                );
                yield* emitInterruptedSummary();
              });
            }
            case "chat.cancel": {
              return requestCancel(command.workspaceId).pipe(Effect.asVoid);
            }
            case "workspace.setConfig": {
              return Effect.gen(function* () {
                const { workspaceId, configId, value } = command;
                // Persist first (model/thinking only; mode is runtime-only so
                // it returns false without failing), then mirror into ACP.
                yield* Effect.orDie(
                  historyStore.setWorkspaceConfigPref({
                    workspaceId,
                    configId,
                    value,
                  })
                );
                const connection = connections.get(workspaceId);
                if (connection === undefined) {
                  // No live session: the preference applies cleanly when the
                  // session opens next; replay the saved selection.
                  yield* emitWorkspaceConfigSnapshot(workspaceId);
                  return;
                }
                const updated = yield* connection
                  .setConfigOption(configId, value)
                  .pipe(
                    Effect.catch(() =>
                      Effect.succeed<readonly ConfigOptionDto[]>([])
                    )
                  );
                if (updated.length > 0) {
                  yield* applyConfigOptions(workspaceId, updated);
                  return;
                }
                console.warn(
                  "[chat-hub] set_config_option returned no options",
                  {
                    workspaceId,
                    configId,
                  }
                );
                const current = configByWorkspace.get(workspaceId);
                if (current !== undefined) {
                  yield* applyConfigOptions(
                    workspaceId,
                    withConfigValue(current, configId, value)
                  );
                }
              });
            }
            case "workspace.subscribe": {
              return Effect.gen(function* () {
                for (const [
                  permissionId,
                  entry,
                ] of pendingPermissions.entries()) {
                  if (
                    !entry.claimed &&
                    entry.workspaceId === command.workspaceId
                  ) {
                    console.log("[chat-hub] permission.replay", {
                      workspaceId: entry.workspaceId,
                      turnId: entry.turnId,
                      permissionId,
                      toolCallId: entry.payload.toolCallId,
                    });
                    yield* broadcast({
                      type: "acp.update",
                      workspaceId: entry.workspaceId,
                      turnId: entry.turnId,
                      seq: 0,
                      blockId: permissionId,
                      settled: false,
                      payload: entry.payload,
                    });
                    yield* broadcast({
                      type: "workspace.status",
                      workspaceId: entry.workspaceId,
                      status: "needs_approval",
                    });
                  }
                }
                // Queue + interruption state replay for reconnecting clients,
                // plus the live config options and last coalesced usage so a
                // fresh renderer reconstructs the composer and context state.
                yield* emitQueueUpdated(command.workspaceId);
                yield* emitWorkspaceConfigSnapshot(command.workspaceId);
                yield* emitUsageSnapshot(command.workspaceId);
                yield* emitInterruptedSummary();
              });
            }
            case "mission.action": {
              return Effect.gen(function* () {
                const outcome = yield* missionAction(
                  command.workspaceId,
                  command.action
                ).pipe(
                  Effect.catch((error: MissionError) =>
                    Effect.gen(function* () {
                      console.warn("[chat-hub] mission.action failed", {
                        action: command.action,
                        code: error.code,
                        workspaceId: command.workspaceId,
                      });
                      yield* broadcast({
                        type: "server.error",
                        workspaceId: command.workspaceId,
                        message: error.message,
                      });
                      return null;
                    })
                  )
                );
                if (outcome === null) {
                  return;
                }
                yield* emitWorkspaceConfigSnapshot(command.workspaceId);
              });
            }
            case "permission.reply": {
              const entry = pendingPermissions.get(command.permissionId);
              console.log("[chat-hub] permission.reply", {
                permissionId: command.permissionId,
                optionId: command.optionId,
                found: entry !== undefined,
                claimed: entry?.claimed ?? false,
              });
              if (entry !== undefined && !entry.claimed) {
                entry.claimed = true;
                return Effect.gen(function* () {
                  yield* Deferred.succeed(entry.deferred, {
                    outcome: {
                      outcome: "selected",
                      optionId: command.optionId,
                    },
                  });
                  yield* broadcast({
                    type: "workspace.status",
                    workspaceId: entry.workspaceId,
                    status: "streaming",
                  });
                });
              }
              return Effect.void;
            }
          }
        };

        // Announce interrupted workspaces at startup (no-op until the first
        // client connects; re-emitted on every WS connect and subscribe).
        yield* Effect.forkIn(hubScope)(emitInterruptedSummary());

        return {
          subscribe,
          registerConnection,
          broadcast,
          handleCommand,
          getMissionRow: (workspaceId: string) =>
            Effect.orDie(historyStore.getWorkspaceRow(workspaceId)),
          missionAction,
          missionTools,
        };
      })
    );
}
