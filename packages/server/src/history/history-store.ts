import { Context, Effect, Layer, Schema } from "effect";
import { and, asc, desc, eq, inArray, lt } from "drizzle-orm";
import { randomUUID } from "node:crypto";

import { openDb } from "../db/db.ts";
import { blocks, turns } from "../db/schema.ts";
import type { BlockDto, BlockPayload, TurnSummaryDto } from "../protocol.ts";

const runTx = <T>(sqlite: { exec: (sql: string) => void }, fn: () => T): T => {
  sqlite.exec("BEGIN");
  try {
    const result = fn();
    sqlite.exec("COMMIT");
    return result;
  } catch (error) {
    sqlite.exec("ROLLBACK");
    throw error;
  }
};

export class HistoryError extends Schema.TaggedError<HistoryError>()("HistoryError", {
  message: Schema.String,
}) {}

interface BufferedBlockRow {
  readonly id: string;
  readonly turnId: string;
  readonly workspaceId: string;
  readonly kind: BlockPayload["kind"];
  content: BlockPayload;
  status: "streaming" | "settled";
  readonly seq: number;
}

export interface TurnCreated {
  readonly turnId: string;
  readonly turnSeq: number;
  readonly userBlockId: string;
  readonly userBlockSeq: number;
}

export interface BlockWritten {
  readonly blockId: string;
  readonly seq: number;
}

const FLUSH_INTERVAL_MS = 250;

export class HistoryStore extends Context.Service<
  HistoryStore,
  {
    readonly seedWorkspace: (input: {
      readonly projectId: string;
      readonly projectName: string;
      readonly projectRootPath: string;
      readonly workspaceId: string;
      readonly workspaceKind: "plan" | "mission";
      readonly workspaceName: string;
    }) => Effect.Effect<void, HistoryError>;
    readonly createTurn: (
      workspaceId: string,
      userText: string,
    ) => Effect.Effect<TurnCreated, HistoryError>;
    readonly appendStreamingBlock: (
      workspaceId: string,
      turnId: string,
      kind: "text" | "thinking",
      payload: BlockPayload,
    ) => Effect.Effect<BlockWritten, HistoryError>;
    readonly appendToStreamingBlock: (
      blockId: string,
      payload: BlockPayload,
    ) => Effect.Effect<void, HistoryError>;
    readonly settleBlock: (blockId: string) => Effect.Effect<void, HistoryError>;
    readonly upsertToolBlock: (
      workspaceId: string,
      turnId: string,
      toolCallId: string,
      payload: Extract<BlockPayload, { kind: "tool_call" }>,
    ) => Effect.Effect<BlockWritten, HistoryError>;
    readonly createPendingPermission: (input: {
      readonly workspaceId: string;
      readonly turnId: string;
      readonly toolCallId: string;
      readonly title: string;
      readonly options: readonly { readonly optionId: string; readonly label: string }[];
    }) => Effect.Effect<string, HistoryError>;
    readonly completeTurn: (
      turnId: string,
      status: "completed" | "interrupted" | "cancelled" | "error",
    ) => Effect.Effect<void, HistoryError>;
    readonly markInterruptedTurns: () => Effect.Effect<readonly string[], HistoryError>;
    readonly listTurns: (input: {
      readonly workspaceId: string;
      readonly beforeSeq?: number | undefined;
      readonly limit: number;
    }) => Effect.Effect<readonly TurnSummaryDto[], HistoryError>;
    readonly flush: Effect.Effect<void, HistoryError>;
  }
>()("@sakti/HistoryStore") {
  static readonly layer = (dbPath: string): Layer.Layer<HistoryStore, HistoryError> =>
    Layer.effect(
      HistoryStore,
      Effect.gen(function* () {
        const { db, sqlite } = yield* Effect.try({
          try: () => openDb(dbPath),
          catch: (error) =>
            new HistoryError({ message: `failed to open database: ${String(error)}` }),
        });
        sqlite.exec("UPDATE turns SET status = 'interrupted' WHERE status = 'streaming'");

        // Buffered streaming rows, flushed to SQLite every ~250ms and
        // immediately on tool_call / permission / turn boundaries. Seqs are
        // allocated immediately from an in-memory per-workspace cursor so
        // broadcast events carry the final seq, matching persisted order.
        const buffered = new Map<string, BufferedBlockRow>();
        const toolBlockIds = new Map<string, string>();
        const nextSeqCache = new Map<string, number>();

        const loadNextSeq = (workspaceId: string): number => {
          const cached = nextSeqCache.get(workspaceId);
          if (cached !== undefined) {
            return cached;
          }
          const row = sqlite
            .prepare("SELECT next_seq FROM workspaces WHERE id = ?")
            .get(workspaceId) as { next_seq: number } | undefined;
          const nextSeq = row?.next_seq ?? 1;
          nextSeqCache.set(workspaceId, nextSeq);
          return nextSeq;
        };

        const allocateSeq = (workspaceId: string): number => {
          const seq = loadNextSeq(workspaceId);
          nextSeqCache.set(workspaceId, seq + 1);
          sqlite
            .prepare(
              "UPDATE workspaces SET next_seq = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
            )
            .run(seq + 1, workspaceId);
          return seq;
        };

        const runDb = <A>(operation: () => A): Effect.Effect<A, HistoryError> =>
          Effect.try({
            try: operation,
            catch: (error) =>
              new HistoryError({ message: `database operation failed: ${String(error)}` }),
          });

        const upsertBlockStatement = sqlite.prepare(
          `INSERT INTO blocks (id, turn_id, workspace_id, seq, kind, content_json, raw_payload_json, status)
           VALUES (?, ?, ?, ?, ?, ?, NULL, ?)
           ON CONFLICT(id) DO UPDATE SET
             content_json = excluded.content_json,
             status = excluded.status,
             updated_at = CURRENT_TIMESTAMP`,
        );

        const flush = Effect.gen(function* () {
          if (buffered.size === 0) {
            return;
          }
          // Rows stay buffered after flush: upsert makes rewrites idempotent,
          // and dropping them here would silently discard later appends
          // between the 250ms ticks. Removal happens when a row settles.
          const rows = [...buffered.values()];
          yield* runDb(() => {
            runTx(sqlite, () => {
              for (const row of rows) {
                upsertBlockStatement.run(
                  row.id,
                  row.turnId,
                  row.workspaceId,
                  row.seq,
                  row.kind,
                  JSON.stringify(row.content),
                  row.status,
                );
              }
            });
          });
        });

        // Buffered flush timer, torn down when the layer scope closes.
        yield* Effect.acquireRelease(
          Effect.sync(() => {
            const timer = setInterval(() => {
              Effect.runPromise(
                Effect.catchIf(
                  flush,
                  () => true,
                  () => Effect.void,
                ),
              );
            }, FLUSH_INTERVAL_MS);
            return timer;
          }),
          (timer) =>
            Effect.sync(() => {
              clearInterval(timer);
            }),
        );

        const seedWorkspace = (input: {
          readonly projectId: string;
          readonly projectName: string;
          readonly projectRootPath: string;
          readonly workspaceId: string;
          readonly workspaceKind: "plan" | "mission";
          readonly workspaceName: string;
        }): Effect.Effect<void, HistoryError> =>
          runDb(() => {
            sqlite
              .prepare("INSERT OR IGNORE INTO projects (id, name, root_path) VALUES (?, ?, ?)")
              .run(input.projectId, input.projectName, input.projectRootPath);
            sqlite
              .prepare(
                "INSERT OR IGNORE INTO workspaces (id, project_id, kind, name) VALUES (?, ?, ?, ?)",
              )
              .run(input.workspaceId, input.projectId, input.workspaceKind, input.workspaceName);
          });

        const createTurn = (
          workspaceId: string,
          userText: string,
        ): Effect.Effect<TurnCreated, HistoryError> =>
          runDb(() =>
            runTx(sqlite, (): TurnCreated => {
              const turnId = randomUUID();
              const userBlockId = randomUUID();
              sqlite
                .prepare(
                  "INSERT OR IGNORE INTO projects (id, name, root_path) VALUES ('default', 'Default', '.')",
                )
                .run();
              sqlite
                .prepare(
                  "INSERT OR IGNORE INTO workspaces (id, project_id, kind, name) VALUES (?, 'default', 'plan', ?)",
                )
                .run(workspaceId, workspaceId);
              const turnSeq = allocateSeq(workspaceId);
              sqlite
                .prepare(
                  "INSERT INTO turns (id, workspace_id, seq, status, user_text) VALUES (?, ?, ?, 'streaming', ?)",
                )
                .run(turnId, workspaceId, turnSeq, userText);
              const userBlockSeq = allocateSeq(workspaceId);
              sqlite
                .prepare(
                  "INSERT INTO blocks (id, turn_id, workspace_id, seq, kind, content_json, status) VALUES (?, ?, ?, ?, 'text', ?, 'settled')",
                )
                .run(
                  userBlockId,
                  turnId,
                  workspaceId,
                  userBlockSeq,
                  JSON.stringify({ kind: "text", text: userText } satisfies BlockPayload),
                );
              return { turnId, turnSeq, userBlockId, userBlockSeq };
            }),
          );

        const appendStreamingBlock = (
          workspaceId: string,
          turnId: string,
          kind: "text" | "thinking",
          payload: BlockPayload,
        ): Effect.Effect<BlockWritten, HistoryError> =>
          Effect.sync(() => {
            const blockId = randomUUID();
            const seq = allocateSeq(workspaceId);
            buffered.set(blockId, {
              id: blockId,
              turnId,
              workspaceId,
              kind,
              content: payload,
              status: "streaming",
              seq,
            });
            return { blockId, seq };
          });

        const appendToStreamingBlock = (
          blockId: string,
          payload: BlockPayload,
        ): Effect.Effect<void, HistoryError> =>
          Effect.sync(() => {
            const row = buffered.get(blockId);
            if (row === undefined) {
              return;
            }
            if (row.content.kind === "text" && payload.kind === "text") {
              row.content = { kind: "text", text: row.content.text + payload.text };
            } else if (row.content.kind === "thinking" && payload.kind === "thinking") {
              row.content = { kind: "thinking", text: row.content.text + payload.text };
            }
          });

        const settleBlock = (blockId: string): Effect.Effect<void, HistoryError> =>
          Effect.gen(function* () {
            const row = buffered.get(blockId);
            if (row !== undefined) {
              row.status = "settled";
            }
            yield* flush;
            buffered.delete(blockId);
          });

        const upsertToolBlock = (
          workspaceId: string,
          turnId: string,
          toolCallId: string,
          payload: Extract<BlockPayload, { kind: "tool_call" }>,
        ): Effect.Effect<BlockWritten, HistoryError> =>
          Effect.gen(function* () {
            const existing = toolBlockIds.get(toolCallId);
            const settled = payload.status !== "pending";
            if (existing !== undefined) {
              const row = buffered.get(existing);
              if (row !== undefined) {
                row.content = payload;
                row.status = settled ? "settled" : "streaming";
                yield* flush;
                if (settled) {
                  buffered.delete(existing);
                }
                return { blockId: existing, seq: 0 };
              }
              // The row already settled and left the buffer; update in place.
              yield* runDb(() => {
                sqlite
                  .prepare(
                    "UPDATE blocks SET content_json = ?, status = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
                  )
                  .run(JSON.stringify(payload), settled ? "settled" : "streaming", existing);
              });
              return { blockId: existing, seq: 0 };
            }
            const blockId = randomUUID();
            const seq = allocateSeq(workspaceId);
            toolBlockIds.set(toolCallId, blockId);
            buffered.set(blockId, {
              id: blockId,
              turnId,
              workspaceId,
              kind: "tool_call",
              content: payload,
              status: settled ? "settled" : "streaming",
              seq,
            });
            yield* flush;
            if (settled) {
              buffered.delete(blockId);
            }
            return { blockId, seq };
          });

        const createPendingPermission = (input: {
          readonly workspaceId: string;
          readonly turnId: string;
          readonly toolCallId: string;
          readonly title: string;
          readonly options: readonly { readonly optionId: string; readonly label: string }[];
        }): Effect.Effect<string, HistoryError> =>
          Effect.gen(function* () {
            const permissionId = randomUUID();
            yield* runDb(() => {
              sqlite
                .prepare(
                  "INSERT INTO pending_permissions (id, workspace_id, turn_id, tool_call_id, title, options_json) VALUES (?, ?, ?, ?, ?, ?)",
                )
                .run(
                  permissionId,
                  input.workspaceId,
                  input.turnId,
                  input.toolCallId,
                  input.title,
                  JSON.stringify(input.options),
                );
            });
            return permissionId;
          });

        const completeTurn = (
          turnId: string,
          status: "completed" | "interrupted" | "cancelled" | "error",
        ): Effect.Effect<void, HistoryError> =>
          Effect.gen(function* () {
            yield* flush;
            yield* runDb(() => {
              sqlite
                .prepare(
                  "UPDATE turns SET status = ?, completed_at = CURRENT_TIMESTAMP WHERE id = ?",
                )
                .run(status, turnId);
            });
          });

        const markInterruptedTurns = (): Effect.Effect<readonly string[], HistoryError> =>
          runDb(() => {
            const rows = sqlite
              .prepare("SELECT id FROM turns WHERE status = 'streaming'")
              .all() as { id: string }[];
            sqlite
              .prepare(
                "UPDATE turns SET status = 'interrupted', completed_at = CURRENT_TIMESTAMP WHERE status = 'streaming'",
              )
              .run();
            return rows.map((row) => row.id);
          });

        const toBlockDto = (row: typeof blocks.$inferSelect): BlockDto => ({
          id: row.id,
          seq: row.seq,
          kind: row.kind as BlockPayload["kind"],
          payload: JSON.parse(row.contentJson) as BlockPayload,
          status: row.status as BlockDto["status"],
        });

        const listTurns = (input: {
          readonly workspaceId: string;
          readonly beforeSeq?: number | undefined;
          readonly limit: number;
        }): Effect.Effect<readonly TurnSummaryDto[], HistoryError> =>
          Effect.gen(function* () {
            yield* flush;
            const turnRows = yield* runDb(() =>
              db
                .select()
                .from(turns)
                .where(
                  and(
                    eq(turns.workspaceId, input.workspaceId),
                    input.beforeSeq !== undefined ? lt(turns.seq, input.beforeSeq) : undefined,
                  ),
                )
                .orderBy(desc(turns.seq))
                .limit(input.limit)
                .all(),
            );
            if (turnRows.length === 0) {
              return [];
            }
            const blockRows = yield* runDb(() =>
              db
                .select()
                .from(blocks)
                .where(
                  inArray(
                    blocks.turnId,
                    turnRows.map((row) => row.id),
                  ),
                )
                .orderBy(asc(blocks.seq))
                .all(),
            );
            const blocksByTurn = new Map<string, BlockDto[]>();
            for (const row of blockRows) {
              const list = blocksByTurn.get(row.turnId) ?? [];
              list.push(toBlockDto(row));
              blocksByTurn.set(row.turnId, list);
            }
            return turnRows
              .map((row) => ({
                id: row.id,
                seq: row.seq,
                status: row.status as TurnSummaryDto["status"],
                userText: row.userText,
                createdAt: row.createdAt,
                blocks: blocksByTurn.get(row.id) ?? [],
              }))
              .reverse();
          });

        return {
          seedWorkspace,
          createTurn,
          appendStreamingBlock,
          appendToStreamingBlock,
          settleBlock,
          upsertToolBlock,
          createPendingPermission,
          completeTurn,
          markInterruptedTurns,
          listTurns,
          flush,
        };
      }),
    );
}
