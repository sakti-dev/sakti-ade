import { randomUUID } from "node:crypto";

import { Context, Deferred, Effect, Exit, Layer, Scope, Schema } from "effect";
import type { ChildProcessSpawner } from "effect/process";
import type { Socket, SocketError } from "effect/socket/Socket";

import {
  connect,
  harnessCommand,
  type AcpConnection,
  type AcpConnectionError,
} from "../harness/acp-client.ts";
import { HistoryStore } from "../history/history-store.ts";
import type {
  AcpToolKind,
  BlockPayload,
  ClientCommand,
  ServerEvent,
} from "../protocol.ts";

export class ChatHubError extends Schema.TaggedError<ChatHubError>()(
  "ChatHubError",
  {
    message: Schema.String,
  }
) {}

interface Subscriber {
  readonly send: (event: ServerEvent) => Effect.Effect<void, unknown>;
}

interface ActiveTurn {
  readonly turnId: string;
  readonly openBlocks: Map<
    "text" | "thinking",
    { readonly blockId: string; readonly seq: number }
  >;
  readonly toolCalls: Map<string, Extract<BlockPayload, { kind: "tool_call" }>>;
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
  }
>()("@sakti/ChatHub") {
  static readonly layer = (options: {
    readonly harnessScriptPath: string;
  }): Layer.Layer<
    ChatHub,
    never,
    HistoryStore | ChildProcessSpawner.ChildProcessSpawner
  > =>
    Layer.effect(
      ChatHub,
      Effect.gen(function* () {
        const historyStore = yield* HistoryStore;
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
        const pendingPermissions = new Map<string, PendingPermission>();
        const reattachingWorkspaces = new Set<string>();
        const initializedSessions = new Set<string>();
        const HARNESS_ID = "vibe-acp";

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
          if (reattachingWorkspaces.has(workspaceId)) {
            return Effect.void;
          }
          const active = activeTurns.get(workspaceId);
          if (active === undefined) {
            return Effect.void;
          }
          const update = (params as { update?: AcpUpdateFrame } | undefined)
            ?.update;
          if (update === undefined) {
            return Effect.void;
          }
          const chunkText =
            update.content && !Array.isArray(update.content)
              ? ((update.content as { text?: string }).text ?? "")
              : "";
          switch (update.sessionUpdate) {
            case "agent_message_chunk": {
              return handleChunk(workspaceId, active, "text", chunkText);
            }
            case "agent_thought_chunk": {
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
            return connection;
          });

        const endTurn = (
          workspaceId: string,
          turnId: string,
          status: "completed" | "interrupted" | "cancelled" | "error"
        ): Effect.Effect<void> =>
          Effect.gen(function* () {
            const active = activeTurns.get(workspaceId);
            if (active !== undefined) {
              for (const open of active.openBlocks.values()) {
                yield* Effect.orDie(historyStore.settleBlock(open.blockId));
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
          });

        const runTurn = (
          workspaceId: string,
          turnId: string,
          text: string
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > =>
          Effect.matchEffect(
            Effect.gen(function* () {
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
                if (session.kind === "new") {
                  const handoff = yield* Effect.orDie(
                    historyStore.buildHandoffSummary(workspaceId, turnId)
                  );
                  if (handoff !== null) {
                    console.log("[chat-hub] session.handoff_injected", {
                      workspaceId,
                      turnId,
                      handoffLength: handoff.length,
                    });
                    promptText = `Previous conversation context (restored from local history after harness session reset):\n${handoff}\n\nCurrent user message:\n${text}`;
                  }
                }
              }

              return yield* connection.prompt(promptText);
            }),
            {
              onFailure: (error: ChatHubError | AcpConnectionError) =>
                Effect.gen(function* () {
                  console.error("[chat-hub] runTurn failed", {
                    workspaceId,
                    turnId,
                    error: error.message,
                  });
                  connections.delete(workspaceId);
                  initializedSessions.delete(workspaceId);
                  reattachingWorkspaces.delete(workspaceId);
                  yield* broadcast({
                    type: "server.error",
                    workspaceId,
                    message: error.message,
                  });
                  yield* endTurn(workspaceId, turnId, "error");
                }),
              onSuccess: () => endTurn(workspaceId, turnId, "completed"),
            }
          );

        const handleCommand = (
          command: ClientCommand
        ): Effect.Effect<
          void,
          never,
          ChildProcessSpawner.ChildProcessSpawner
        > => {
          switch (command.type) {
            case "chat.send": {
              return Effect.gen(function* () {
                if (activeTurns.has(command.workspaceId)) {
                  yield* broadcast({
                    type: "server.error",
                    workspaceId: command.workspaceId,
                    message: "workspace already has an active turn",
                  });
                  return;
                }
                const created = yield* Effect.orDie(
                  historyStore.createTurn(command.workspaceId, command.text)
                );
                console.log("[chat-hub] chat.send", {
                  workspaceId: command.workspaceId,
                  turnId: created.turnId,
                  seq: created.turnSeq,
                });
                activeTurns.set(command.workspaceId, {
                  turnId: created.turnId,
                  openBlocks: new Map(),
                  toolCalls: new Map(),
                });
                yield* broadcast({
                  type: "turn.ack",
                  workspaceId: command.workspaceId,
                  turnId: created.turnId,
                  seq: created.turnSeq,
                  userBlockId: created.userBlockId,
                  timestamp: created.createdAt,
                });
                yield* broadcast({
                  type: "workspace.status",
                  workspaceId: command.workspaceId,
                  status: "streaming",
                });
                yield* runTurn(
                  command.workspaceId,
                  created.turnId,
                  command.text
                ).pipe(Effect.forkIn(hubScope));
              });
            }
            case "chat.cancel": {
              return Effect.gen(function* () {
                const active = activeTurns.get(command.workspaceId);
                if (active === undefined) {
                  return;
                }
                yield* endTurn(command.workspaceId, active.turnId, "cancelled");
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

        return { subscribe, registerConnection, broadcast, handleCommand };
      })
    );
}
