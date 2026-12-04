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
import type { BlockPayload, ClientCommand, ServerEvent } from "../protocol.ts";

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
  readonly toolCalls: Map<
    string,
    {
      readonly title: string;
      readonly toolKind: "read" | "edit" | "command" | "other";
    }
  >;
}

interface AcpUpdateFrame {
  readonly sessionUpdate?: string;
  readonly content?: { readonly type?: string; readonly text?: string };
  readonly toolCallId?: string;
  readonly title?: string;
  readonly kind?: string;
  readonly status?: string;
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
  if (status === "error") {
    return "error";
  }
  return "pending";
};

const TOOL_KIND_MAP: Record<string, "read" | "edit" | "command"> = {
  bash: "command",
  command: "command",
  edit: "edit",
  execute: "command",
  find: "read",
  grep: "read",
  read: "read",
  read_file: "read",
  search: "read",
  search_replace: "edit",
  shell: "command",
  write_file: "edit",
};

const asToolKind = (
  kind: string | undefined,
  title?: string
): "read" | "edit" | "command" | "other" => {
  if (kind && kind in TOOL_KIND_MAP) {
    return TOOL_KIND_MAP[kind];
  }
  const prefix = title?.split(":")[0]?.trim().toLowerCase();
  if (prefix && prefix in TOOL_KIND_MAP) {
    return TOOL_KIND_MAP[prefix];
  }
  return "other";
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
          readonly deferred: Deferred.Deferred<unknown>;
          claimed: boolean;
        }

        const connections = new Map<string, AcpConnection>();
        const pendingPermissions = new Map<string, PendingPermission>();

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
            const prev = active.toolCalls.get(update.toolCallId);
            const title =
              update.title !== undefined && update.title.length > 0
                ? update.title
                : (prev?.title ?? "");
            const toolKind =
              update.kind !== undefined
                ? asToolKind(update.kind, title)
                : (prev?.toolKind ?? asToolKind(undefined, title));
            active.toolCalls.set(update.toolCallId, { title, toolKind });
            const payload: Extract<BlockPayload, { kind: "tool_call" }> = {
              kind: "tool_call",
              toolCallId: update.toolCallId,
              title,
              toolKind,
              status: asAcpToolStatus(update.status),
            };
            console.log("[chat-hub] tool_call", {
              workspaceId,
              toolCallId: payload.toolCallId,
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
          const active = activeTurns.get(workspaceId);
          if (active === undefined) {
            return Effect.void;
          }
          const update = (params as { update?: AcpUpdateFrame } | undefined)
            ?.update;
          if (update === undefined) {
            return Effect.void;
          }
          switch (update.sessionUpdate) {
            case "agent_message_chunk": {
              return handleChunk(
                workspaceId,
                active,
                "text",
                update.content?.text ?? ""
              );
            }
            case "agent_thought_chunk": {
              return handleChunk(
                workspaceId,
                active,
                "thinking",
                update.content?.text ?? ""
              );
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
            const scope = yield* Scope.make();
            const connection = yield* connect({
              command: harnessCommand(options.harnessScriptPath),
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
                  const permissionId = randomUUID();
                  const deferred = yield* Deferred.make<unknown>();
                  pendingPermissions.set(permissionId, {
                    claimed: false,
                    deferred,
                    turnId: active.turnId,
                    workspaceId,
                  });
                  console.log("[chat-hub] permission.request", {
                    workspaceId,
                    turnId: active.turnId,
                    permissionId,
                    toolCallId: p.toolCall?.toolCallId ?? permissionId,
                    title: p.toolCall?.title ?? "Permission requested",
                    options: (p.options ?? []).map((o) => o.optionId),
                  });
                  yield* broadcast({
                    type: "acp.update",
                    workspaceId,
                    turnId: active.turnId,
                    seq: 0,
                    blockId: permissionId,
                    settled: false,
                    payload: {
                      kind: "permission",
                      toolCallId: p.toolCall?.toolCallId ?? permissionId,
                      title: p.toolCall?.title ?? "Permission requested",
                      options: (p.options ?? []).map((o) => ({
                        optionId: o.optionId ?? "allow",
                        label: o.name ?? o.optionId ?? "Allow",
                      })),
                    },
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
            Effect.flatMap(getOrCreateConnection(workspaceId), (connection) =>
              connection.prompt(text)
            ),
            {
              onFailure: (error: ChatHubError | AcpConnectionError) =>
                Effect.gen(function* () {
                  console.error("[chat-hub] runTurn failed", {
                    workspaceId,
                    turnId,
                    error: error.message,
                  });
                  connections.delete(workspaceId);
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
              return Effect.void;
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
