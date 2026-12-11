import { randomUUID } from "node:crypto";
import path from "node:path";
import type { DatabaseSync } from "node:sqlite";

import { and, asc, desc, eq, inArray, isNull, lt } from "drizzle-orm";
import { Context, Effect, Layer, Schema } from "effect";

import { openDb } from "../db/db.ts";
import {
  blocks,
  planProgressUpdates,
  projects,
  queuedMessages,
  turns,
  workspaces,
} from "../db/schema.ts";
import { dialectForHarnessId } from "../harness/acp-dialect.ts";
import type { RegisteredProviderSpec } from "../harness/harness-contracts.ts";
import { logFor } from "../logging/logger.ts";
import type { PendingMaxBuildPlan } from "../mission/mission-service.ts";
import type {
  TaskEdgeInput,
  TaskSpecInput,
} from "../orchestration/dag-graph.ts";
import type { OrchestrationDb } from "../orchestration/orchestration-store.ts";
import {
  CURRENT_REVIEW_TURNS_SQL,
  RESUMABLE_REVIEWS_SQL,
} from "../orchestration/resumable-reviews.ts";
import type { ReviewTurnReservation } from "../orchestration/resumable-reviews.ts";
import type {
  BlockDto,
  BlockPayload,
  ConfigOptionDto,
  HarnessSettingsDto,
  InterruptedWorkspaceDto,
  PermissionMode,
  MissionApprovalDto,
  MissionPhase,
  MissionWorkflow,
  ProfileDto,
  ProfileRoles,
  ProjectDto,
  ProjectWithWorkspacesDto,
  QueuedMessageDto,
  TurnSummaryDto,
  WorkspaceKind,
  WorkspaceRowDto,
} from "../protocol.ts";
import { createProfileStore } from "./profiles-store.ts";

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

export class HistoryError extends new Schema.TaggedError<HistoryError>()(
  "HistoryError",
  {
    message: Schema.String,
  }
) {}

const nowIso = (): string => new Date().toISOString();

interface BufferedBlockRow {
  readonly id: string;
  readonly turnId: string;
  readonly workspaceId: string;
  readonly kind: BlockPayload["kind"];
  content: BlockPayload;
  status: "streaming" | "settled";
  readonly seq: number;
  readonly createdAt: string;
  updatedAt: string;
}

export interface TurnCreated {
  readonly turnId: string;
  readonly turnSeq: number;
  readonly userBlockId: string;
  readonly userBlockSeq: number;
  readonly createdAt: number;
}

export interface BlockWritten {
  readonly blockId: string;
  readonly seq: number;
}

export interface WorkspaceSessionInfo {
  readonly workspaceId: string;
  readonly cwd: string;
  readonly harnessId: string | null;
  readonly harnessSessionId: string | null;
}

/** Where a workspace runs on disk plus its project/kind classification. */
export interface WorkspaceLocation {
  readonly workspaceId: string;
  readonly projectId: string;
  readonly kind: WorkspaceKind;
  readonly cwd: string;
}

/** Id of the auto-created Plan workspace for a project. */
export const planWorkspaceId = (projectId: string): string =>
  `${projectId}:plan`;

/** Lifecycle phase seeded for a fresh workspace row of each kind. */
const seedWorkspacePhase = (
  kind: "plan" | "mission" | "worker"
): "done" | "specify" | "build" => {
  if (kind === "plan") {
    return "done";
  }
  if (kind === "worker") {
    return "build";
  }
  return "specify";
};

/** Persisted composer preferences for one workspace (migration 4 columns). */
export interface WorkspaceConfigPrefs {
  readonly workspaceId: string;
  readonly modelId: string | null;
  readonly thinkingLevel: string | null;
}

/**
 * One background tool that was still running when the workspace lost it
 * (`interrupted` = connection loss / restart, `cancelled` = `chat.cancel`).
 * Consumed by the next `buildHandoffSummary`, which appends a concise note.
 */
export interface InterruptedBackgroundEntry {
  readonly title: string;
  readonly reason: "interrupted" | "cancelled";
}

/** Per-harness native session state stored in `workspace_harness_sessions`. */
export interface WorkspaceHarnessSessionDto {
  readonly workspaceId: string;
  readonly harnessId: string;
  readonly harnessSessionId: string;
  readonly lastSeenTurnSeq: number;
  readonly handoffPending: boolean;
}

/** Optional filters/bounds for `HistoryStore.buildHandoffSummary`. */
export interface HandoffSummaryOptions {
  readonly limit?: number | undefined;
  readonly afterSeq?: number | undefined;
  readonly includeBackgroundNote?: boolean | undefined;
}

const MAX_HANDOFF_CHARS = 48 * 1024;
const DEFAULT_HANDOFF_TURNS = 24;
const MAX_HANDOFF_TOOL_OUTPUT_CHARS = 2000;
const MAX_HANDOFF_TEXT_CHARS = 4000;
const MAX_INTERRUPTED_BACKGROUND_ENTRIES = 8;
const CONTINUATION_MARKER_TEXT = "(background work continuation)";
const SLASH_COMMAND_PATTERN = /(^|\s)\/([a-zA-Z][\w:-]*)(?=\s|$|[.,;:!?])/gu;

/**
 * Inserts U+2060 WORD JOINER after `/` on standalone slash tokens so harnesses
 * like Antigravity do not execute historical `/compact` or `/init` commands
 * when replaying handoff text.
 */
const quoteSlashCommands = (value: string): string =>
  value.replaceAll(SLASH_COMMAND_PATTERN, "$1/\u2060$2");

/**
 * Appends the interrupted-background-work note (Phase 5) to a formatted
 * handoff and respects the total char cap (keeping the note intact at the
 * tail if truncation is ever needed for a single oversized turn).
 */
const appendHandoffNote = (formatted: string, note: string): string => {
  if (formatted.length === 0) {
    return note;
  }
  const withNote = note.length > 0 ? `${formatted}\n---\n${note}` : formatted;
  if (withNote.length <= MAX_HANDOFF_CHARS) {
    return withNote;
  }
  return withNote.slice(withNote.length - MAX_HANDOFF_CHARS);
};

/** Formats one `tool_call` block (output capped at 2,000 chars) for handoff. */
const formatHandoffTool = (
  payload: Extract<BlockPayload, { kind: "tool_call" }>
): string | null => {
  if (!payload.title) {
    return null;
  }
  const statusPart =
    payload.exitCode === undefined
      ? payload.status
      : `${payload.status}, exit ${payload.exitCode}`;
  const header = `${payload.title} (${statusPart})`;
  const rawOutput = payload.output?.trim();
  if (!rawOutput) {
    return header;
  }
  const clipped =
    rawOutput.length <= MAX_HANDOFF_TOOL_OUTPUT_CHARS
      ? rawOutput
      : `${rawOutput.slice(0, MAX_HANDOFF_TOOL_OUTPUT_CHARS)}...[truncated]`;
  return `${header}\nTool output: ${quoteSlashCommands(clipped)}`;
};

/** Formats one historical turn for cross-harness handoff injection. */
const formatHandoffTurn = (
  userText: string,
  turnBlocks: readonly BlockDto[]
): string => {
  const texts: string[] = [];
  const tools: string[] = [];
  for (const block of turnBlocks.slice(1)) {
    if (block.payload.kind === "text" && block.payload.text.trim()) {
      texts.push(block.payload.text.trim());
    } else if (block.payload.kind === "tool_call") {
      const formatted = formatHandoffTool(block.payload);
      if (formatted !== null) {
        tools.push(formatted);
      }
    }
  }
  const parts = [`User: ${quoteSlashCommands(userText.trim())}`];
  if (tools.length > 0) {
    parts.push(`Tools:\n${tools.slice(-12).join("\n")}`);
  }
  if (texts.length > 0) {
    const assistantCombined = texts.join("\n").trim();
    const clippedAssistant =
      assistantCombined.length <= MAX_HANDOFF_TEXT_CHARS
        ? assistantCombined
        : assistantCombined.slice(
            assistantCombined.length - MAX_HANDOFF_TEXT_CHARS
          );
    parts.push(`Assistant: ${quoteSlashCommands(clippedAssistant)}`);
  }
  return parts.join("\n");
};

/**
 * Packs pre-formatted turns newest-first on turn boundaries inside
 * `budgetChars`, returning them in chronological order. If the newest single
 * turn exceeds `budgetChars` on its own, it is kept (clipped to `budgetChars`)
 * so a handoff is never empty.
 */
const selectHandoffTurnsNewestFirst = (
  newestFirstTurns: readonly string[],
  budgetChars: number
): string => {
  const selectedReversed: string[] = [];
  let totalChars = 0;
  for (const entry of newestFirstTurns) {
    const separatorChars = selectedReversed.length > 0 ? 5 : 0; // "\n---\n"
    if (totalChars + separatorChars + entry.length <= budgetChars) {
      selectedReversed.push(entry);
      totalChars += separatorChars + entry.length;
      continue;
    }
    if (selectedReversed.length === 0) {
      selectedReversed.push(
        entry.length <= budgetChars
          ? entry
          : entry.slice(entry.length - budgetChars)
      );
    }
    break;
  }
  return selectedReversed.reverse().join("\n---\n");
};

/**
 * Phase 5 & 6 boot recovery: splits crashing `'streaming'` turns into:
 * - Dispatched (`dispatched_at IS NOT NULL`): marked `'interrupted'` for
 *   `"Resume All"` + Phase 5 unfinished background-work recovery.
 * - Undispatched (`dispatched_at IS NULL`): marked `'cancelled'` and restored
 *   into `queued_messages` (preserving FIFO ahead of queued follow-ups) so
 *   unsent messages are never lost or turned into bogus `"Continue"` prompts.
 */
const recoverCrashingTurnsAtBoot = (
  sqlite: DatabaseSync,
  interruptedBackground: InterruptedBackgroundStore
): void => {
  const streamingTurns = sqlite
    .prepare(
      `SELECT t.id, t.workspace_id, t.user_text, t.dispatched_at, t.verify_round,
        review.turn_id AS current_review_turn_id
       FROM turns t
       LEFT JOIN (${CURRENT_REVIEW_TURNS_SQL}) review ON review.turn_id = t.id
       WHERE t.status = 'streaming' ORDER BY t.seq ASC`
    )
    .all() as {
    id: string;
    workspace_id: string;
    user_text: string;
    dispatched_at: string | null;
    verify_round: number | null;
    current_review_turn_id: string | null;
  }[];
  if (streamingTurns.length === 0) {
    return;
  }
  const now = nowIso();
  const dispatchedTurns: { id: string; workspace_id: string }[] = [];
  const undispatchedByWorkspace = new Map<
    string,
    { id: string; user_text: string }[]
  >();
  for (const row of streamingTurns) {
    // A reviewer prompt must never enter the ordinary user-message replay queue.
    // Once a local review turn exists, provider acceptance can be ambiguous.
    const taggedReview = row.id.startsWith("review:");
    const isReview =
      taggedReview ||
      row.verify_round !== null ||
      row.current_review_turn_id !== null;
    if (isReview) {
      const runId = taggedReview ? row.id.split(":")[1] : undefined;
      runTx(sqlite, () => {
        sqlite
          .prepare(
            "UPDATE turns SET status = 'interrupted', completed_at = ? WHERE id = ?"
          )
          .run(now, row.id);
        if (runId) {
          sqlite
            .prepare(`INSERT INTO orchestration_messages(id, run_id, task_id, sender, kind, body, generation, created_at, delivery_state)
              SELECT ?, r.id, t.id, 'watchdog', 'progress', ?, r.consumer_generation, ?, 'delivered'
              FROM orchestration_runs r JOIN orchestration_tasks t ON t.run_id = r.id WHERE r.id = ? LIMIT 1`)
            .run(
              randomUUID(),
              "Review interrupted by restart. Press Resume All to continue the review.",
              now,
              runId
            );
        }
      });
      logFor("history").warn({
        event: "review.interrupted",
        runId,
        turnId: row.id,
        workspaceId: row.workspace_id,
      });
      continue;
    }
    if (row.dispatched_at === null) {
      sqlite
        .prepare(
          "UPDATE turns SET status = 'cancelled', completed_at = ? WHERE id = ?"
        )
        .run(now, row.id);
      const list = undispatchedByWorkspace.get(row.workspace_id) ?? [];
      list.push({ id: row.id, user_text: row.user_text });
      undispatchedByWorkspace.set(row.workspace_id, list);
    } else {
      dispatchedTurns.push({ id: row.id, workspace_id: row.workspace_id });
      sqlite
        .prepare(
          "UPDATE turns SET status = 'interrupted', completed_at = ? WHERE id = ?"
        )
        .run(now, row.id);
    }
  }
  if (dispatchedTurns.length > 0) {
    interruptedBackground.recover(dispatchedTurns);
  }
  for (const [workspaceId, turnsToRestore] of undispatchedByWorkspace) {
    const restorable = turnsToRestore.filter(
      (turn) =>
        turn.user_text.trim().length > 0 &&
        turn.user_text !== CONTINUATION_MARKER_TEXT
    );
    if (restorable.length === 0) {
      continue;
    }
    runTx(sqlite, () => {
      // Shift any existing queued items out of positions 1..k cleanly so
      // unique(workspace_id, position) never collides while keeping FIFO.
      sqlite
        .prepare(
          "UPDATE queued_messages SET position = position + 1000000 WHERE workspace_id = ?"
        )
        .run(workspaceId);
      for (const [index, turn] of restorable.entries()) {
        sqlite
          .prepare(
            "INSERT INTO queued_messages (id, workspace_id, position, text, created_at) VALUES (?, ?, ?, ?, ?)"
          )
          .run(randomUUID(), workspaceId, index + 1, turn.user_text, now);
      }
      const rows = sqlite
        .prepare(
          "SELECT id FROM queued_messages WHERE workspace_id = ? ORDER BY position"
        )
        .all(workspaceId) as { id: string }[];
      for (const [index, row] of rows.entries()) {
        sqlite
          .prepare("UPDATE queued_messages SET position = ? WHERE id = ?")
          .run(index + 1, row.id);
      }
    });
  }
};

/**
 * SQLite-backed per-harness native session map (`workspace_harness_sessions`).
 */
const createHarnessSessionStore = (sqlite: DatabaseSync) => {
  const get = (
    workspaceId: string,
    harnessId: string
  ): WorkspaceHarnessSessionDto | null => {
    const row = sqlite
      .prepare(
        `SELECT workspace_id, harness_id, harness_session_id, last_seen_turn_seq, handoff_pending
         FROM workspace_harness_sessions
         WHERE workspace_id = ? AND harness_id = ?`
      )
      .get(workspaceId, harnessId) as
      | {
          workspace_id: string;
          harness_id: string;
          harness_session_id: string;
          last_seen_turn_seq: number;
          handoff_pending: number;
        }
      | undefined;
    if (row === undefined) {
      return null;
    }
    return {
      workspaceId: row.workspace_id,
      harnessId: row.harness_id,
      harnessSessionId: row.harness_session_id,
      lastSeenTurnSeq: row.last_seen_turn_seq,
      handoffPending: row.handoff_pending === 1,
    };
  };

  const recordOpened = (input: {
    readonly workspaceId: string;
    readonly harnessId: string;
    readonly harnessSessionId: string;
    readonly handoffPending: boolean;
  }): void => {
    const now = nowIso();
    const existing = get(input.workspaceId, input.harnessId);
    const sameSession =
      existing !== null && existing.harnessSessionId === input.harnessSessionId;
    const nextSeq = sameSession ? existing.lastSeenTurnSeq : 0;
    sqlite
      .prepare(
        `INSERT INTO workspace_harness_sessions (
           workspace_id, harness_id, harness_session_id, last_seen_turn_seq, handoff_pending, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(workspace_id, harness_id) DO UPDATE SET
           harness_session_id = excluded.harness_session_id,
           last_seen_turn_seq = excluded.last_seen_turn_seq,
           handoff_pending = excluded.handoff_pending,
           updated_at = excluded.updated_at`
      )
      .run(
        input.workspaceId,
        input.harnessId,
        input.harnessSessionId,
        nextSeq,
        input.handoffPending ? 1 : 0,
        now
      );
    sqlite
      .prepare(
        "UPDATE workspaces SET harness_id = ?, harness_session_id = ?, updated_at = ? WHERE id = ?"
      )
      .run(input.harnessId, input.harnessSessionId, now, input.workspaceId);
  };

  const markDelivered = (input: {
    readonly workspaceId: string;
    readonly harnessId: string;
    readonly harnessSessionId: string;
    readonly turnId: string;
  }): void => {
    const turnRow = sqlite
      .prepare("SELECT seq FROM turns WHERE id = ?")
      .get(input.turnId) as { seq: number } | undefined;
    const turnSeq = turnRow?.seq ?? 0;
    const now = nowIso();
    sqlite
      .prepare(
        `INSERT INTO workspace_harness_sessions (
           workspace_id, harness_id, harness_session_id, last_seen_turn_seq, handoff_pending, updated_at
         ) VALUES (?, ?, ?, ?, 0, ?)
         ON CONFLICT(workspace_id, harness_id) DO UPDATE SET
           harness_session_id = excluded.harness_session_id,
           last_seen_turn_seq = CASE
             WHEN workspace_harness_sessions.harness_session_id = excluded.harness_session_id
               THEN MAX(workspace_harness_sessions.last_seen_turn_seq, excluded.last_seen_turn_seq)
             ELSE excluded.last_seen_turn_seq
           END,
           handoff_pending = 0,
           updated_at = excluded.updated_at`
      )
      .run(
        input.workspaceId,
        input.harnessId,
        input.harnessSessionId,
        turnSeq,
        now
      );
  };

  const clear = (workspaceId: string, harnessId: string): void => {
    sqlite
      .prepare(
        "DELETE FROM workspace_harness_sessions WHERE workspace_id = ? AND harness_id = ?"
      )
      .run(workspaceId, harnessId);
  };

  return { clear, get, markDelivered, recordOpened };
};

/**
 * SQLite-backed store for the per-workspace `interrupted_background_json`
 * column (Phase 5). Kept at module scope so the `HistoryStore.layer` body
 * stays small: `read`/`merge`/`write` power `recordInterruptedBackgroundWork`,
 * `consumeNote` powers `buildHandoffSummary`, and `recover` runs at boot to
 * record still-running background tools found on crashed turns.
 */
interface InterruptedBackgroundStore {
  readonly read: (workspaceId: string) => InterruptedBackgroundEntry[];
  readonly merge: (
    workspaceId: string,
    entries: readonly InterruptedBackgroundEntry[]
  ) => void;
  /** Reads, clears, and formats the note; the note is emitted exactly once. */
  readonly consumeNote: (workspaceId: string) => string;
  readonly recover: (
    crashedTurns: readonly {
      readonly id: string;
      readonly workspace_id: string;
    }[]
  ) => void;
}

const createInterruptedBackgroundStore = (
  sqlite: DatabaseSync
): InterruptedBackgroundStore => {
  const read = (workspaceId: string): InterruptedBackgroundEntry[] => {
    const row = sqlite
      .prepare(
        "SELECT interrupted_background_json FROM workspaces WHERE id = ?"
      )
      .get(workspaceId) as
      | { interrupted_background_json: string | null }
      | undefined;
    if (row?.interrupted_background_json == null) {
      return [];
    }
    try {
      const parsed: unknown = JSON.parse(row.interrupted_background_json);
      if (!Array.isArray(parsed)) {
        return [];
      }
      return parsed.filter(
        (entry): entry is InterruptedBackgroundEntry =>
          typeof entry === "object" &&
          entry !== null &&
          typeof (entry as { title?: unknown }).title === "string" &&
          ((entry as { reason?: unknown }).reason === "interrupted" ||
            (entry as { reason?: unknown }).reason === "cancelled")
      );
    } catch {
      return [];
    }
  };

  const write = (
    workspaceId: string,
    entries: readonly InterruptedBackgroundEntry[]
  ): void => {
    sqlite
      .prepare(
        "UPDATE workspaces SET interrupted_background_json = ?, updated_at = ? WHERE id = ?"
      )
      .run(
        entries.length === 0 ? null : JSON.stringify(entries),
        nowIso(),
        workspaceId
      );
  };

  /** Merges new entries into the stored list (deduped by title). */
  const merge = (
    workspaceId: string,
    entries: readonly InterruptedBackgroundEntry[]
  ): void => {
    const merged = read(workspaceId);
    const known = new Set(merged.map((entry) => entry.title));
    for (const entry of entries) {
      if (entry.title.trim().length === 0 || known.has(entry.title)) {
        continue;
      }
      merged.push(entry);
      known.add(entry.title);
      if (merged.length >= MAX_INTERRUPTED_BACKGROUND_ENTRIES) {
        break;
      }
    }
    write(workspaceId, merged);
  };

  /** Formats the concise handoff note for recorded background work. */
  const formatNote = (
    entries: readonly InterruptedBackgroundEntry[]
  ): string => {
    const titlesOf = (reason: InterruptedBackgroundEntry["reason"]): string[] =>
      entries
        .filter((entry) => entry.reason === reason)
        .map((entry) => entry.title.slice(0, 120))
        .slice(0, 6);
    const parts: string[] = [];
    const interrupted = titlesOf("interrupted");
    if (interrupted.length > 0) {
      parts.push(
        `Background work interrupted by restart: ${interrupted.join(", ")}`
      );
    }
    const cancelled = titlesOf("cancelled");
    if (cancelled.length > 0) {
      parts.push(`Background work cancelled: ${cancelled.join(", ")}`);
    }
    return parts.join("; ");
  };

  const consumeNote = (workspaceId: string): string => {
    const entries = read(workspaceId);
    write(workspaceId, []);
    return formatNote(entries);
  };

  /**
   * Phase 5 boot recovery: scans the tool_call blocks of turns that were
   * still `streaming` at boot and records the ones the workspace's dialect
   * classifies as background work and that never reached a terminal state.
   */
  const recover = (
    crashedTurns: readonly {
      readonly id: string;
      readonly workspace_id: string;
    }[]
  ): void => {
    if (crashedTurns.length === 0) {
      return;
    }
    const blockRows = sqlite
      .prepare(
        `SELECT workspace_id, content_json FROM blocks
         WHERE turn_id IN (${crashedTurns.map(() => "?").join(", ")})
           AND kind = 'tool_call'`
      )
      .all(...crashedTurns.map((turn) => turn.id)) as {
      workspace_id: string;
      content_json: string;
    }[];
    const harnessIdByWorkspace = new Map<string, string | null>();
    const entriesByWorkspace = new Map<string, InterruptedBackgroundEntry[]>();
    for (const row of blockRows) {
      let payload: BlockPayload;
      try {
        payload = JSON.parse(row.content_json) as BlockPayload;
      } catch {
        continue;
      }
      if (payload.kind !== "tool_call" || payload.status !== "pending") {
        continue;
      }
      let harnessId = harnessIdByWorkspace.get(row.workspace_id);
      if (harnessId === undefined) {
        const workspaceRow = sqlite
          .prepare("SELECT harness_id FROM workspaces WHERE id = ?")
          .get(row.workspace_id) as { harness_id: string | null } | undefined;
        harnessId = workspaceRow?.harness_id ?? null;
        harnessIdByWorkspace.set(row.workspace_id, harnessId);
      }
      const dialect = dialectForHarnessId(harnessId);
      const isBackground =
        dialect.isBackgroundToolCall?.({
          sessionUpdate: "tool_call_update",
          toolCallId: payload.toolCallId,
          title: payload.title,
          kind: payload.toolKind,
          toolName: payload.toolName,
          rawInput: payload.rawInput,
          status: payload.status,
        }) === true;
      if (!isBackground) {
        continue;
      }
      const list = entriesByWorkspace.get(row.workspace_id) ?? [];
      list.push({
        title: payload.title || payload.toolCallId,
        reason: "interrupted",
      });
      entriesByWorkspace.set(row.workspace_id, list);
    }
    for (const [workspaceId, entries] of entriesByWorkspace) {
      merge(workspaceId, entries);
    }
  };

  return { consumeNote, merge, read, recover };
};

const asOptionalString = (value: unknown): string | undefined =>
  typeof value === "string" ? value : undefined;

const asOptionalWorkflow = (value: unknown): MissionWorkflow | undefined =>
  value === "full" || value === "hotfix" || value === "onboarding"
    ? value
    : undefined;

const asOptionalRecord = (
  value: unknown
): Record<string, unknown> | undefined =>
  typeof value === "object" && value !== null
    ? (value as Record<string, unknown>)
    : undefined;

/** Decodes one persisted `TaskSpecInput` of an Approve to Build DAG spec. */
const parsePlannedTask = (value: unknown): TaskSpecInput | undefined => {
  const record = asOptionalRecord(value);
  if (record === undefined) {
    return undefined;
  }
  const key = asOptionalString(record.key)?.trim();
  const title = asOptionalString(record.title)?.trim();
  const description = asOptionalString(record.description);
  if (
    key === undefined ||
    key.length === 0 ||
    title === undefined ||
    description === undefined
  ) {
    return undefined;
  }
  const { role } = record;
  const taskRole =
    role === "contract" ||
    role === "worker" ||
    role === "wire" ||
    role === "verify"
      ? role
      : undefined;
  return {
    description,
    key,
    title,
    ...(taskRole === undefined ? {} : { role: taskRole }),
    ...(Array.isArray(record.ownedPaths)
      ? {
          ownedPaths: record.ownedPaths.filter(
            (path): path is string => typeof path === "string"
          ),
        }
      : {}),
    ...(typeof record.outputSchemaJson === "string" ||
    record.outputSchemaJson === null
      ? { outputSchemaJson: record.outputSchemaJson as string | null }
      : {}),
    ...(typeof record.maxRetries === "number"
      ? { maxRetries: record.maxRetries }
      : {}),
    ...(typeof record.harnessId === "string"
      ? { harnessId: record.harnessId }
      : {}),
    ...(Array.isArray(record.todos)
      ? {
          todos: record.todos.filter(
            (todo): todo is string => typeof todo === "string"
          ),
        }
      : {}),
  };
};

/** Decodes one persisted `TaskEdgeInput` of an Approve to Build DAG spec. */
const parsePlannedEdge = (value: unknown): TaskEdgeInput | undefined => {
  const record = asOptionalRecord(value);
  if (record === undefined) {
    return undefined;
  }
  const fromKey = asOptionalString(record.fromKey)?.trim();
  const toKey = asOptionalString(record.toKey)?.trim();
  if (fromKey === undefined || toKey === undefined) {
    return undefined;
  }
  const { kind } = record;
  return {
    fromKey,
    toKey,
    ...(kind === "contract_data" ? { kind } : {}),
  };
};

const parsePlannedTaskList = (
  value: unknown
): readonly TaskSpecInput[] | undefined => {
  if (!Array.isArray(value)) {
    return undefined;
  }
  const tasks = value.map(parsePlannedTask);
  return tasks.some((task) => task === undefined)
    ? undefined
    : tasks.filter((task): task is TaskSpecInput => task !== undefined);
};

const parsePlannedEdgeList = (
  value: unknown
): readonly TaskEdgeInput[] | undefined => {
  if (!Array.isArray(value)) {
    return undefined;
  }
  const edges = value.map(parsePlannedEdge);
  return edges.some((edge) => edge === undefined)
    ? undefined
    : edges.filter((edge): edge is TaskEdgeInput => edge !== undefined);
};

/**
 * Tolerant decode of a persisted `pending_max_build_json` row: a Mission whose
 * freeze payload is unreadable simply has no pending plan, so `launch_workers`
 * falls back to its explicit `tasks` instead of starting a broken run.
 */
const parsePendingMaxBuild = (
  raw: string | null
): PendingMaxBuildPlan | null => {
  if (raw === null) {
    return null;
  }
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw) as unknown;
  } catch {
    return null;
  }
  const record = asOptionalRecord(parsed);
  if (record === undefined) {
    return null;
  }
  const specSummary = asOptionalString(record.specSummary) ?? "";
  const tasks = parsePlannedTaskList(record.tasks);
  if (tasks === undefined || tasks.length === 0) {
    return null;
  }
  return {
    edges: parsePlannedEdgeList(record.edges) ?? [],
    specSummary,
    tasks,
  };
};

/**
 * Tolerant decode for a stored `plan_progress_updates.payload_json` row; any
 * malformed payload reads `null` so one bad row cannot break Plan dispatch.
 */
const parseMissionProgressDigest = (
  raw: string
): MissionProgressDigest | null => {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw) as unknown;
  } catch {
    return null;
  }
  if (typeof parsed !== "object" || parsed === null) {
    return null;
  }
  const record = parsed as Record<string, unknown>;
  const missionId = asOptionalString(record.missionId);
  const name = asOptionalString(record.name);
  const workflow = asOptionalWorkflow(record.workflow);
  const { outcome } = record;
  if (
    missionId === undefined ||
    name === undefined ||
    workflow === undefined ||
    (outcome !== "merged" && outcome !== "done")
  ) {
    return null;
  }
  return {
    baseBranch: asOptionalString(record.baseBranch) ?? null,
    branch: asOptionalString(record.branch) ?? null,
    completedAt: asOptionalString(record.completedAt) ?? "",
    diffStat: asOptionalString(record.diffStat) ?? null,
    goal: asOptionalString(record.goal) ?? null,
    missionId,
    name,
    outcome,
    summary: asOptionalString(record.summary) ?? null,
    workflow,
  };
};

const parseApproveMissionGate = (
  parsed: Record<string, unknown>
): MissionApprovalDto | null => {
  const name = asOptionalString(parsed.name);
  const goal = asOptionalString(parsed.goal);
  const branchPreview = asOptionalString(parsed.branchPreview);
  const baseBranch = asOptionalString(parsed.baseBranch);
  if (
    name === undefined ||
    goal === undefined ||
    branchPreview === undefined ||
    baseBranch === undefined
  ) {
    return null;
  }
  const workflow = asOptionalWorkflow(parsed.workflow);
  return {
    baseBranch,
    branchPreview,
    goal,
    harnessId: asOptionalString(parsed.harnessId) ?? null,
    kind: "approve_mission",
    name,
    requestedAt: asOptionalString(parsed.requestedAt) ?? "",
    ...(workflow === undefined ? {} : { workflow }),
  };
};

const parseApproveBuildGate = (
  parsed: Record<string, unknown>
): MissionApprovalDto | null => {
  const specSummary = asOptionalString(parsed.specSummary);
  if (specSummary === undefined) {
    return null;
  }
  const mode = parsed.recommendedMode;
  const recommendedMode =
    mode === "seq" || mode === "dag" || mode === "max" ? mode : undefined;
  const shortSummary = asOptionalString(parsed.shortSummary);
  const tasks = parsePlannedTaskList(parsed.tasks);
  const edges = parsePlannedEdgeList(parsed.edges);
  return {
    branchName: asOptionalString(parsed.branchName) ?? null,
    ...(edges === undefined ? {} : { edges }),
    kind: "approve_build",
    ...(recommendedMode === undefined ? {} : { recommendedMode }),
    requestedAt: asOptionalString(parsed.requestedAt) ?? "",
    ...(shortSummary === undefined ? {} : { shortSummary }),
    specSummary,
    ...(typeof parsed.taskCount === "number"
      ? { taskCount: parsed.taskCount }
      : {}),
    ...(tasks === undefined ? {} : { tasks }),
  };
};

const parseApproveOnboardingGate = (
  parsed: Record<string, unknown>
): MissionApprovalDto | null => {
  const summary = asOptionalString(parsed.summary) ?? "";
  const commitMessage = asOptionalString(parsed.commitMessage);
  return {
    ...(commitMessage === undefined ? {} : { commitMessage }),
    kind: "approve_onboarding",
    requestedAt: asOptionalString(parsed.requestedAt) ?? "",
    summary,
  };
};

/** Decodes persisted gate approvals; malformed JSON reads empty. */
const parseApproval = (raw: string | null): MissionApprovalDto | null => {
  if (raw === null) {
    return null;
  }
  try {
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    if (parsed.kind === "approve_mission") {
      return parseApproveMissionGate(parsed);
    }
    if (parsed.kind === "approve_build") {
      return parseApproveBuildGate(parsed);
    }
    if (parsed.kind === "approve_onboarding") {
      return parseApproveOnboardingGate(parsed);
    }
    return null;
  } catch {
    return null;
  }
};

/** Fields a Mission lifecycle transition may change on one workspace row. */
export interface MissionRowUpdate {
  readonly workspaceId: string;
  readonly status?: "todo" | "in_progress" | "in_review" | "done" | "archived";
  readonly phase?: MissionPhase;
  readonly workflow?: MissionWorkflow;
  readonly branch?: string | null;
  readonly worktreePath?: string | null;
  readonly specSummary?: string | null;
  readonly verifyRound?: number;
  /** `null` clears the gate; `undefined` leaves it untouched. */
  readonly pendingApproval?: MissionApprovalDto | null;
  /**
   * **Max Parallel** DAG awaiting `launch_workers`; `null` clears it once the
   * Leader starts the run, `undefined` leaves it untouched.
   */
  readonly pendingMaxBuild?: PendingMaxBuildPlan | null;
}

export interface MissionRowCreate {
  readonly workspaceId: string;
  /** Harness assigned by `create_mission({ harnessId })`; defaults to vibe-acp. */
  readonly harnessId?: string | undefined;
  /** Profile role defaults applied to the new Mission (`null` = harness default). */
  readonly modelId?: string | null | undefined;
  readonly thinkingLevel?: string | null | undefined;
  /** True when `create_mission({ harnessId })` pinned the harness explicitly. */
  readonly overridesProfile?: boolean | undefined;
  readonly projectId: string;
  readonly name: string;
  readonly branch: string;
  readonly baseBranch: string;
  /** `null` for onboarding Missions, which run directly in the project root. */
  readonly worktreePath: string | null;
  readonly goal: string;
  readonly status: "todo" | "in_progress" | "in_review" | "done" | "archived";
  readonly phase: MissionPhase;
  readonly workflow?: MissionWorkflow | undefined;
}

const FLUSH_INTERVAL_MS = 250;

/**
 * Silent Plan progress report for one completed Mission. Enqueued when a
 * Mission merges, is marked done, or finishes onboarding; injected into the
 * next outbound Plan `session/prompt` as `<system_progress_update>` and never
 * written into persisted turn text.
 */
export interface MissionProgressDigest {
  readonly missionId: string;
  readonly name: string;
  readonly workflow: MissionWorkflow;
  readonly outcome: "merged" | "done";
  readonly branch: string | null;
  readonly baseBranch: string | null;
  readonly goal: string | null;
  readonly summary: string | null;
  readonly diffStat: string | null;
  readonly completedAt: string;
}

export class HistoryStore extends Context.Service<
  HistoryStore,
  {
    readonly seedWorkspace: (input: {
      readonly projectId: string;
      readonly projectName: string;
      readonly projectRootPath: string;
      readonly workspaceId: string;
      readonly workspaceKind: "plan" | "mission" | "worker";
      readonly workspaceName: string;
      /** Owning Mission of a `worker` workspace. */
      readonly parentWorkspaceId?: string | undefined;
    }) => Effect.Effect<void, HistoryError>;
    readonly createTurn: (
      workspaceId: string,
      userText: string,
      review?: ReviewTurnReservation
    ) => Effect.Effect<TurnCreated, HistoryError>;
    readonly appendStreamingBlock: (
      workspaceId: string,
      turnId: string,
      kind: "text" | "thinking",
      payload: BlockPayload
    ) => Effect.Effect<BlockWritten, HistoryError>;
    readonly appendToStreamingBlock: (
      blockId: string,
      payload: BlockPayload
    ) => Effect.Effect<void, HistoryError>;
    readonly settleBlock: (
      blockId: string
    ) => Effect.Effect<void, HistoryError>;
    readonly upsertToolBlock: (
      workspaceId: string,
      turnId: string,
      toolCallId: string,
      payload: Extract<BlockPayload, { kind: "tool_call" }>
    ) => Effect.Effect<BlockWritten, HistoryError>;
    readonly createPendingPermission: (input: {
      readonly workspaceId: string;
      readonly turnId: string;
      readonly toolCallId: string;
      readonly title: string;
      readonly options: readonly {
        readonly optionId: string;
        readonly label: string;
      }[];
    }) => Effect.Effect<string, HistoryError>;
    readonly completeTurn: (
      turnId: string,
      status: "completed" | "interrupted" | "cancelled" | "error"
    ) => Effect.Effect<void, HistoryError>;
    readonly markInterruptedTurns: () => Effect.Effect<
      readonly string[],
      HistoryError
    >;
    readonly listTurns: (input: {
      readonly workspaceId: string;
      readonly beforeSeq?: number | undefined;
      readonly limit: number;
    }) => Effect.Effect<readonly TurnSummaryDto[], HistoryError>;
    readonly getWorkspaceSession: (
      workspaceId: string
    ) => Effect.Effect<WorkspaceSessionInfo | null, HistoryError>;
    readonly setWorkspaceSession: (input: {
      readonly workspaceId: string;
      readonly harnessId: string;
      readonly harnessSessionId: string | null;
    }) => Effect.Effect<void, HistoryError>;
    readonly setTurnHarnessSession: (input: {
      readonly turnId: string;
      readonly harnessId: string;
      readonly harnessSessionId: string;
    }) => Effect.Effect<void, HistoryError>;
    /** Persisted client permission mode; null when never set. */
    readonly getWorkspacePermissionMode: (
      workspaceId: string
    ) => Effect.Effect<PermissionMode | null, HistoryError>;
    readonly setWorkspacePermissionMode: (
      workspaceId: string,
      mode: PermissionMode
    ) => Effect.Effect<void, HistoryError>;
    /** Per-harness binary overrides stored by Settings (`harness_settings`). */
    readonly harnessBinaryOverrides: () => Effect.Effect<
      Partial<Record<"vibe-acp" | "antigravity", string>>,
      HistoryError
    >;
    /**
     * Inserts a `Switched from X to Y` notice turn immediately before
     * `targetTurnId` when the workspace has an earlier non-notice turn whose
     * harness differs from `toHarnessId`. Returns null on empty workspaces or
     * same-harness turns.
     */
    readonly recordHarnessSwitchNoticeBeforeTurn: (input: {
      readonly workspaceId: string;
      readonly targetTurnId: string;
      readonly toHarnessId: string;
      readonly labelForHarness: (harnessId: string) => string;
    }) => Effect.Effect<
      | (BlockWritten & {
          readonly turnId: string;
          readonly fromHarnessId: string;
          readonly payload: Extract<BlockPayload, { kind: "notice" }>;
        })
      | null,
      HistoryError
    >;
    /** Persisted model/thinking preferences; null when the id is unknown. */
    readonly getWorkspaceConfig: (
      workspaceId: string
    ) => Effect.Effect<WorkspaceConfigPrefs | null, HistoryError>;
    /**
     * Persists one config preference (`model_id` / `thinking_level`); other
     * config ids (e.g. `mode`) are runtime-only and ignored here.
     */
    readonly setWorkspaceConfigPref: (input: {
      readonly workspaceId: string;
      readonly configId: string;
      readonly value: string;
    }) => Effect.Effect<boolean, HistoryError>;
    /** Appends one settled, immutable block (notices, system dividers). */
    readonly appendSettledBlock: (input: {
      readonly workspaceId: string;
      readonly turnId: string;
      readonly kind: BlockPayload["kind"];
      readonly payload: BlockPayload;
    }) => Effect.Effect<BlockWritten, HistoryError>;
    /** Appends a standalone completed notice turn (e.g. settled gate checkpoints). */
    readonly appendStandaloneNotice: (input: {
      readonly workspaceId: string;
      readonly payload: Extract<BlockPayload, { kind: "notice" }>;
      readonly harnessId?: string | undefined;
    }) => Effect.Effect<
      BlockWritten & { readonly turnId: string },
      HistoryError
    >;
    readonly markTurnDispatched: (
      turnId: string
    ) => Effect.Effect<void, HistoryError>;
    readonly getWorkspaceHarnessSession: (
      workspaceId: string,
      harnessId: string
    ) => Effect.Effect<WorkspaceHarnessSessionDto | null, HistoryError>;
    readonly recordWorkspaceHarnessSessionOpened: (input: {
      readonly workspaceId: string;
      readonly harnessId: string;
      readonly harnessSessionId: string;
      readonly handoffPending: boolean;
    }) => Effect.Effect<void, HistoryError>;
    readonly markWorkspaceHarnessSessionDelivered: (input: {
      readonly workspaceId: string;
      readonly harnessId: string;
      readonly harnessSessionId: string;
      readonly turnId: string;
    }) => Effect.Effect<void, HistoryError>;
    readonly clearWorkspaceHarnessSession: (
      workspaceId: string,
      harnessId: string
    ) => Effect.Effect<void, HistoryError>;
    readonly buildHandoffSummary: (
      workspaceId: string,
      excludeTurnId: string,
      limitOrOptions?: number | HandoffSummaryOptions
    ) => Effect.Effect<string | null, HistoryError>;
    /**
     * Records background tools that were still running when the workspace
     * lost them (cancel or connection loss / restart). The next
     * `buildHandoffSummary` appends a concise note for these and clears them.
     */
    readonly recordInterruptedBackgroundWork: (input: {
      readonly workspaceId: string;
      readonly entries: readonly InterruptedBackgroundEntry[];
    }) => Effect.Effect<void, HistoryError>;
    readonly enqueueQueuedMessage: (input: {
      readonly workspaceId: string;
      readonly text: string;
    }) => Effect.Effect<QueuedMessageDto, HistoryError>;
    readonly listQueuedMessages: (
      workspaceId: string
    ) => Effect.Effect<readonly QueuedMessageDto[], HistoryError>;
    /** Returns the message's workspace id, or null when the id is unknown. */
    readonly editQueuedMessage: (input: {
      readonly messageId: string;
      readonly text: string;
    }) => Effect.Effect<string | null, HistoryError>;
    /** Returns the message's workspace id, or null when the id is unknown. */
    readonly deleteQueuedMessage: (
      messageId: string
    ) => Effect.Effect<string | null, HistoryError>;
    readonly takeQueuedMessage: (
      workspaceId: string,
      messageId?: string
    ) => Effect.Effect<QueuedMessageDto | null, HistoryError>;
    readonly listInterruptedWorkspaces: () => Effect.Effect<
      readonly InterruptedWorkspaceDto[],
      HistoryError
    >;
    readonly listProjects: () => Effect.Effect<
      readonly ProjectWithWorkspacesDto[],
      HistoryError
    >;
    readonly getProjectByRootPath: (
      rootPath: string
    ) => Effect.Effect<ProjectWithWorkspacesDto | null, HistoryError>;
    readonly createProject: (input: {
      readonly rootPath: string;
      readonly name?: string | undefined;
      readonly defaultBranch?: string | null | undefined;
    }) => Effect.Effect<ProjectWithWorkspacesDto, HistoryError>;
    /** Deletes a project (workspaces cascade) and returns its workspace ids. */
    readonly deleteProject: (
      projectId: string
    ) => Effect.Effect<readonly string[], HistoryError>;
    /** Resolves a workspace's disk location; null when the id is unknown. */
    readonly getWorkspaceLocation: (
      workspaceId: string
    ) => Effect.Effect<WorkspaceLocation | null, HistoryError>;
    /** One persisted workspace row (Mission fields included). */
    readonly getWorkspaceRow: (
      workspaceId: string
    ) => Effect.Effect<WorkspaceRowDto | null, HistoryError>;
    /** The owning Mission of a `worker` workspace; `null` for any other row. */
    readonly getWorkspaceParentId: (
      workspaceId: string
    ) => Effect.Effect<string | null, HistoryError>;
    /** All workspaces of one project ordered by creation. */
    readonly listProjectWorkspaces: (
      projectId: string
    ) => Effect.Effect<readonly WorkspaceRowDto[], HistoryError>;
    /** Persists a new Mission worktree row and returns it. */
    readonly createMissionRow: (
      input: MissionRowCreate
    ) => Effect.Effect<WorkspaceRowDto, HistoryError>;
    /** Applies a Mission lifecycle transition; null when the id is unknown. */
    readonly updateMissionRow: (
      input: MissionRowUpdate
    ) => Effect.Effect<WorkspaceRowDto | null, HistoryError>;
    /** The **Max Parallel** DAG awaiting `launch_workers`; null when none. */
    readonly getPendingMaxBuild: (
      workspaceId: string
    ) => Effect.Effect<PendingMaxBuildPlan | null, HistoryError>;
    /** One project row by id; null when the id is unknown. */
    readonly getProjectById: (
      projectId: string
    ) => Effect.Effect<ProjectWithWorkspacesDto | null, HistoryError>;
    /** Every Profile, built-ins first, ordered by creation. */
    readonly listProfiles: () => Effect.Effect<
      readonly ProfileDto[],
      HistoryError
    >;
    /** One Profile by id; null when the id is unknown. */
    readonly getProfile: (
      profileId: string
    ) => Effect.Effect<ProfileDto | null, HistoryError>;
    /** The Profile named by `app_settings.active_profile_id`. */
    readonly getActiveProfile: () => Effect.Effect<
      ProfileDto | null,
      HistoryError
    >;
    /** Persists the active Profile; false when the id is unknown. */
    readonly setActiveProfileId: (
      profileId: string
    ) => Effect.Effect<boolean, HistoryError>;
    readonly createProfile: (input: {
      readonly name: string;
      readonly roles: ProfileRoles;
      readonly isBuiltin?: boolean | undefined;
    }) => Effect.Effect<ProfileDto, HistoryError>;
    /** Renames and/or re-writes the roles; null when the id is unknown. */
    readonly updateProfile: (input: {
      readonly profileId: string;
      readonly name?: string | undefined;
      readonly roles?: ProfileRoles | undefined;
    }) => Effect.Effect<ProfileDto | null, HistoryError>;
    /**
     * Deletes a Profile and re-points `active_profile_id` when it was active.
     * False when the id is unknown.
     */
    readonly deleteProfile: (
      profileId: string
    ) => Effect.Effect<boolean, HistoryError>;
    /** Cached per-harness rows (`binary_path` + `catalog_json`). */
    readonly harnessSettings: () => Effect.Effect<
      readonly HarnessSettingsDto[],
      HistoryError
    >;
    /** Upserts the user binary path override for one harness. */
    readonly setHarnessBinaryPath: (input: {
      readonly harnessId: string;
      readonly binaryPath: string | null;
    }) => Effect.Effect<void, HistoryError>;
    /** Caches the live `configOptions` catalog discovered for one harness. */
    readonly setHarnessCatalog: (input: {
      readonly harnessId: string;
      readonly configOptions: readonly ConfigOptionDto[];
    }) => Effect.Effect<void, HistoryError>;
    readonly getWorkspaceOverridesProfile: (
      workspaceId: string
    ) => Effect.Effect<boolean, HistoryError>;
    readonly setWorkspaceOverridesProfile: (input: {
      readonly workspaceId: string;
      readonly overrides: boolean;
    }) => Effect.Effect<void, HistoryError>;
    /**
     * Writes a workspace's role config (`harness_id` + model/thinking prefs)
     * in one statement, used by Profile defaults, resets, and role handoffs.
     * A null `harnessId` leaves the harness column untouched.
     */
    readonly setWorkspaceRoleConfig: (input: {
      readonly workspaceId: string;
      readonly harnessId: string | null;
      readonly modelId: string | null;
      readonly thinkingLevel: string | null;
    }) => Effect.Effect<void, HistoryError>;
    /** Every registered ACP provider, built-ins first, ordered by creation. */
    readonly listRegisteredProviders: () => Effect.Effect<
      readonly RegisteredProviderSpec[],
      HistoryError
    >;
    /** Upserts one registered ACP provider by id. */
    readonly upsertRegisteredProvider: (
      spec: RegisteredProviderSpec
    ) => Effect.Effect<void, HistoryError>;
    /**
     * Deletes one registered ACP provider; built-ins are refused. False when
     * the id is unknown or the provider is built-in.
     */
    readonly deleteRegisteredProvider: (
      providerId: string
    ) => Effect.Effect<boolean, HistoryError>;
    /** Queues one silent Plan progress digest for a completed Mission. */
    readonly enqueuePlanProgressUpdate: (input: {
      readonly projectId: string;
      readonly missionId: string;
      readonly digest: MissionProgressDigest;
    }) => Effect.Effect<void, HistoryError>;
    /**
     * Undelivered digests for a project, oldest first, each with its queue row
     * id so the caller can mark exactly those rows delivered.
     */
    readonly listUndeliveredPlanProgressUpdates: (
      projectId: string
    ) => Effect.Effect<
      readonly (MissionProgressDigest & { readonly id: string })[],
      HistoryError
    >;
    /**
     * The most recent `limit` digests for a project (delivered or not),
     * oldest first, for Plan system instructions on spawn/restart.
     */
    readonly listRecentPlanProgressUpdates: (
      projectId: string,
      limit: number
    ) => Effect.Effect<readonly MissionProgressDigest[], HistoryError>;
    /** Stamps `delivered_turn_id`; call only after the prompt dispatched. */
    readonly markPlanProgressUpdatesDelivered: (
      ids: readonly string[],
      turnId: string
    ) => Effect.Effect<void, HistoryError>;
    /**
     * The Drizzle handle plus raw connection behind this store, handed to the
     * co-located Phase 2 `OrchestrationStore` so orchestration writes commit on
     * the same SQLite connection instead of a second one.
     */
    readonly orchestrationDb: OrchestrationDb;
    readonly flush: Effect.Effect<void, HistoryError>;
  }
>()("@sakti/HistoryStore") {
  static readonly layer = (
    dbPath: string
  ): Layer.Layer<HistoryStore, HistoryError> =>
    Layer.effect(
      HistoryStore,
      Effect.gen(function* layer() {
        const { db, sqlite } = yield* Effect.try({
          try: () => openDb(dbPath),
          catch: (error) =>
            new HistoryError({
              message: `failed to open database: ${String(error)}`,
            }),
        });
        const interruptedBackground = createInterruptedBackgroundStore(sqlite);
        const harnessSessionStore = createHarnessSessionStore(sqlite);
        recoverCrashingTurnsAtBoot(sqlite, interruptedBackground);
        const profileStore = createProfileStore(sqlite);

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
              "UPDATE workspaces SET next_seq = ?, updated_at = ? WHERE id = ?"
            )
            .run(seq + 1, nowIso(), workspaceId);
          return seq;
        };

        const runDb = <A>(operation: () => A): Effect.Effect<A, HistoryError> =>
          Effect.try({
            try: operation,
            catch: (error) =>
              new HistoryError({
                message: `database operation failed: ${String(error)}`,
              }),
          });

        const upsertBlockStatement = sqlite.prepare(
          `INSERT INTO blocks (id, turn_id, workspace_id, seq, kind, content_json, raw_payload_json, status, created_at, updated_at)
           VALUES (?, ?, ?, ?, ?, ?, NULL, ?, ?, ?)
           ON CONFLICT(id) DO UPDATE SET
             content_json = excluded.content_json,
             status = excluded.status,
             updated_at = excluded.updated_at`
        );

        const flush = Effect.gen(function* flush() {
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
                  row.createdAt,
                  row.updatedAt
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
                  () => Effect.void
                )
              );
            }, FLUSH_INTERVAL_MS);
            return timer;
          }),
          (timer) =>
            Effect.sync(() => {
              clearInterval(timer);
            })
        );

        const seedWorkspace = (input: {
          readonly projectId: string;
          readonly projectName: string;
          readonly projectRootPath: string;
          readonly workspaceId: string;
          readonly workspaceKind: "plan" | "mission" | "worker";
          readonly workspaceName: string;
          readonly parentWorkspaceId?: string | undefined;
        }): Effect.Effect<void, HistoryError> =>
          runDb(() => {
            const now = nowIso();
            sqlite
              .prepare(
                "INSERT OR IGNORE INTO projects (id, name, root_path, updated_at) VALUES (?, ?, ?, ?)"
              )
              .run(
                input.projectId,
                input.projectName,
                input.projectRootPath,
                now
              );
            sqlite
              .prepare(
                "INSERT OR IGNORE INTO workspaces (id, project_id, kind, name, phase, parent_workspace_id) VALUES (?, ?, ?, ?, ?, ?)"
              )
              .run(
                input.workspaceId,
                input.projectId,
                input.workspaceKind,
                input.workspaceName,
                seedWorkspacePhase(input.workspaceKind),
                input.parentWorkspaceId ?? null
              );
          });

        const reserveReviewTurn = (
          workspaceId: string,
          { round, runId, resumeTurnId }: ReviewTurnReservation
        ): string => {
          if (resumeTurnId !== undefined) {
            const current = sqlite
              .prepare(`SELECT 1 FROM (${RESUMABLE_REVIEWS_SQL})
                WHERE workspace_id = ? AND turn_id = ? AND review_round = ? AND run_id IS ?`)
              .get(workspaceId, resumeTurnId, round, runId ?? null);
            if (current === undefined) {
              throw new Error("Interrupted review is no longer current");
            }
            if (runId !== undefined) {
              sqlite
                .prepare(`UPDATE orchestration_review_handoffs SET state = 'accepted'
                  WHERE run_id = ? AND state = 'failed'`)
                .run(runId);
            }
            return runId === undefined
              ? randomUUID()
              : `review:${runId}:${randomUUID()}`;
          }
          if (runId === undefined) {
            const current = sqlite
              .prepare(`SELECT 1 FROM workspaces WHERE id = ? AND kind = 'mission'
                AND phase = 'verify' AND status = 'in_progress' AND verify_round + 1 = ?`)
              .get(workspaceId, round);
            if (current === undefined) {
              throw new Error("Review round is no longer current");
            }
            return randomUUID();
          }
          const reserved = sqlite
            .prepare(`UPDATE orchestration_review_handoffs SET state = 'accepted'
              WHERE run_id = ? AND state = 'pending'
              AND EXISTS (SELECT 1 FROM orchestration_runs r WHERE r.id = run_id AND r.status = 'completed')
              AND run_id = (SELECT id FROM orchestration_runs WHERE mission_workspace_id = ?
                            ORDER BY created_at DESC, rowid DESC LIMIT 1)`)
            .run(runId, workspaceId);
          const advanced = sqlite
            .prepare(`UPDATE workspaces SET phase = 'verify' WHERE id = ? AND kind = 'mission'
              AND phase = 'build' AND status = 'in_progress' AND verify_round + 1 = ?`)
            .run(workspaceId, round);
          if (!reserved.changes || !advanced.changes) {
            throw new Error("Review reservation is no longer current");
          }
          return `review:${runId}`;
        };

        const createTurn = (
          workspaceId: string,
          userText: string,
          review?: ReviewTurnReservation
        ): Effect.Effect<TurnCreated, HistoryError> =>
          runDb(() =>
            runTx(sqlite, (): TurnCreated => {
              const turnId =
                review === undefined
                  ? randomUUID()
                  : reserveReviewTurn(workspaceId, review);
              const userBlockId = randomUUID();
              sqlite
                .prepare(
                  "INSERT OR IGNORE INTO projects (id, name, root_path) VALUES ('default', 'Default', '.')"
                )
                .run();
              sqlite
                .prepare(
                  "INSERT OR IGNORE INTO workspaces (id, project_id, kind, name) VALUES (?, 'default', 'plan', ?)"
                )
                .run(workspaceId, workspaceId);
              const createdAtMs = Date.now();
              const createdAtIso = new Date(createdAtMs).toISOString();
              const turnSeq = allocateSeq(workspaceId);
              sqlite
                .prepare(
                  `INSERT INTO turns (id, workspace_id, seq, status, user_text, created_at, verify_round)
                   VALUES (?, ?, ?, 'streaming', ?, ?, ?)`
                )
                .run(
                  turnId,
                  workspaceId,
                  turnSeq,
                  userText,
                  createdAtIso,
                  review?.round ?? null
                );
              const userBlockSeq = allocateSeq(workspaceId);
              sqlite
                .prepare(
                  "INSERT INTO blocks (id, turn_id, workspace_id, seq, kind, content_json, status, created_at, updated_at) VALUES (?, ?, ?, ?, 'text', ?, 'settled', ?, ?)"
                )
                .run(
                  userBlockId,
                  turnId,
                  workspaceId,
                  userBlockSeq,
                  JSON.stringify({
                    kind: "text",
                    text: userText,
                  } satisfies BlockPayload),
                  createdAtIso,
                  createdAtIso
                );
              return {
                turnId,
                turnSeq,
                userBlockId,
                userBlockSeq,
                createdAt: createdAtMs,
              };
            })
          );

        const appendStreamingBlock = (
          workspaceId: string,
          turnId: string,
          kind: "text" | "thinking",
          payload: BlockPayload
        ): Effect.Effect<BlockWritten, HistoryError> =>
          Effect.sync(() => {
            const blockId = randomUUID();
            const seq = allocateSeq(workspaceId);
            const now = nowIso();
            buffered.set(blockId, {
              id: blockId,
              turnId,
              workspaceId,
              kind,
              content: payload,
              status: "streaming",
              seq,
              createdAt: now,
              updatedAt: now,
            });
            return { blockId, seq };
          });

        const appendToStreamingBlock = (
          blockId: string,
          payload: BlockPayload
        ): Effect.Effect<void, HistoryError> =>
          Effect.sync(() => {
            const row = buffered.get(blockId);
            if (row === undefined) {
              return;
            }
            if (row.content.kind === "text" && payload.kind === "text") {
              row.content = {
                kind: "text",
                text: row.content.text + payload.text,
              };
              row.updatedAt = nowIso();
            } else if (
              row.content.kind === "thinking" &&
              payload.kind === "thinking"
            ) {
              row.content = {
                kind: "thinking",
                text: row.content.text + payload.text,
              };
              row.updatedAt = nowIso();
            }
          });

        const settleBlock = (
          blockId: string
        ): Effect.Effect<void, HistoryError> =>
          Effect.gen(function* settleBlock() {
            const row = buffered.get(blockId);
            if (row !== undefined) {
              row.status = "settled";
              row.updatedAt = nowIso();
            }
            yield* flush;
            buffered.delete(blockId);
          });

        const upsertToolBlock = (
          workspaceId: string,
          turnId: string,
          toolCallId: string,
          payload: Extract<BlockPayload, { kind: "tool_call" }>
        ): Effect.Effect<BlockWritten, HistoryError> =>
          Effect.gen(function* upsertToolBlock() {
            const existing = toolBlockIds.get(toolCallId);
            const settled = payload.status !== "pending";
            const now = nowIso();
            if (existing !== undefined) {
              const row = buffered.get(existing);
              if (row !== undefined) {
                row.content = payload;
                row.status = settled ? "settled" : "streaming";
                row.updatedAt = now;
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
                    "UPDATE blocks SET content_json = ?, status = ?, updated_at = ? WHERE id = ?"
                  )
                  .run(
                    JSON.stringify(payload),
                    settled ? "settled" : "streaming",
                    now,
                    existing
                  );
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
              createdAt: now,
              updatedAt: now,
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
          readonly options: readonly {
            readonly optionId: string;
            readonly label: string;
          }[];
        }): Effect.Effect<string, HistoryError> =>
          Effect.gen(function* createPendingPermission() {
            const permissionId = randomUUID();
            yield* runDb(() => {
              sqlite
                .prepare(
                  "INSERT INTO pending_permissions (id, workspace_id, turn_id, tool_call_id, title, options_json) VALUES (?, ?, ?, ?, ?, ?)"
                )
                .run(
                  permissionId,
                  input.workspaceId,
                  input.turnId,
                  input.toolCallId,
                  input.title,
                  JSON.stringify(input.options)
                );
            });
            return permissionId;
          });

        const completeTurn = (
          turnId: string,
          status: "completed" | "interrupted" | "cancelled" | "error"
        ): Effect.Effect<void, HistoryError> =>
          Effect.gen(function* completeTurn() {
            yield* flush;
            yield* runDb(() => {
              sqlite
                .prepare(
                  "UPDATE turns SET status = ?, completed_at = ? WHERE id = ?"
                )
                .run(status, nowIso(), turnId);
            });
          });

        const markInterruptedTurns = (): Effect.Effect<
          readonly string[],
          HistoryError
        > =>
          runDb(() => {
            const rows = sqlite
              .prepare("SELECT id FROM turns WHERE status = 'streaming'")
              .all() as { id: string }[];
            sqlite
              .prepare(
                "UPDATE turns SET status = 'interrupted', completed_at = ? WHERE status = 'streaming'"
              )
              .run(nowIso());
            return rows.map((row) => row.id);
          });

        const toBlockDto = (row: typeof blocks.$inferSelect): BlockDto => ({
          id: row.id,
          seq: row.seq,
          kind: row.kind as BlockPayload["kind"],
          payload: JSON.parse(row.contentJson) as BlockPayload,
          status: row.status as BlockDto["status"],
          createdAt: row.createdAt,
          updatedAt: row.updatedAt,
        });

        const listTurns = (input: {
          readonly workspaceId: string;
          readonly beforeSeq?: number | undefined;
          readonly limit: number;
        }): Effect.Effect<readonly TurnSummaryDto[], HistoryError> =>
          Effect.gen(function* listTurns() {
            yield* flush;
            const turnRows = yield* runDb(() =>
              db
                .select()
                .from(turns)
                .where(
                  and(
                    eq(turns.workspaceId, input.workspaceId),
                    input.beforeSeq === undefined
                      ? undefined
                      : lt(turns.seq, input.beforeSeq)
                  )
                )
                .orderBy(desc(turns.seq))
                .limit(input.limit)
                .all()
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
                    turnRows.map((row) => row.id)
                  )
                )
                .orderBy(asc(blocks.seq))
                .all()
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
                completedAt: row.completedAt ?? null,
                blocks: blocksByTurn.get(row.id) ?? [],
              }))
              .reverse();
          });

        const resolveWorkspaceCwd = (
          worktreePath: string | null,
          rootPath: string | null
        ): string => {
          const candidate =
            worktreePath && worktreePath.trim().length > 0
              ? worktreePath
              : rootPath && rootPath.trim().length > 0 && rootPath !== "."
                ? rootPath
                : undefined;
          return candidate ? path.resolve(candidate) : process.cwd();
        };

        const getWorkspaceSession = (
          workspaceId: string
        ): Effect.Effect<WorkspaceSessionInfo | null, HistoryError> =>
          runDb(() => {
            const row = sqlite
              .prepare(
                `SELECT w.id, w.worktree_path, w.harness_id, w.harness_session_id, p.root_path
                 FROM workspaces w
                 LEFT JOIN projects p ON p.id = w.project_id
                 WHERE w.id = ?`
              )
              .get(workspaceId) as
              | {
                  id: string;
                  worktree_path: string | null;
                  harness_id: string | null;
                  harness_session_id: string | null;
                  root_path: string | null;
                }
              | undefined;
            if (row === undefined) {
              return null;
            }
            return {
              workspaceId: row.id,
              cwd: resolveWorkspaceCwd(row.worktree_path, row.root_path),
              harnessId: row.harness_id,
              harnessSessionId: row.harness_session_id,
            };
          });

        const setWorkspaceSession = (input: {
          readonly workspaceId: string;
          readonly harnessId: string;
          readonly harnessSessionId: string | null;
        }): Effect.Effect<void, HistoryError> =>
          runDb(() => {
            sqlite
              .prepare(
                "UPDATE workspaces SET harness_id = ?, harness_session_id = ?, updated_at = ? WHERE id = ?"
              )
              .run(
                input.harnessId,
                input.harnessSessionId,
                nowIso(),
                input.workspaceId
              );
          });

        const setTurnHarnessSession = (input: {
          readonly turnId: string;
          readonly harnessId: string;
          readonly harnessSessionId: string;
        }): Effect.Effect<void, HistoryError> =>
          runDb(() => {
            sqlite
              .prepare(
                "UPDATE turns SET harness_id = ?, harness_session_id = ? WHERE id = ?"
              )
              .run(input.harnessId, input.harnessSessionId, input.turnId);
          });

        const PERMISSION_MODES = new Set<PermissionMode>([
          "ask",
          "accept_edits",
          "full_access",
        ]);

        const getWorkspacePermissionMode = (
          workspaceId: string
        ): Effect.Effect<PermissionMode | null, HistoryError> =>
          runDb(() => {
            const row = sqlite
              .prepare("SELECT permission_mode FROM workspaces WHERE id = ?")
              .get(workspaceId) as
              | { permission_mode: string | null }
              | undefined;
            const value = row?.permission_mode;
            return typeof value === "string" &&
              PERMISSION_MODES.has(value as PermissionMode)
              ? (value as PermissionMode)
              : null;
          });

        const setWorkspacePermissionMode = (
          workspaceId: string,
          mode: PermissionMode
        ): Effect.Effect<void, HistoryError> =>
          runDb(() => {
            sqlite
              .prepare(
                "UPDATE workspaces SET permission_mode = ?, updated_at = ? WHERE id = ?"
              )
              .run(mode, nowIso(), workspaceId);
          });

        const harnessBinaryOverrides = (): Effect.Effect<
          Partial<Record<"vibe-acp" | "antigravity", string>>,
          HistoryError
        > =>
          runDb(() => {
            const rows = sqlite
              .prepare(
                "SELECT harness_id, binary_path FROM harness_settings WHERE binary_path IS NOT NULL"
              )
              .all() as { harness_id: string; binary_path: string }[];
            const overrides: Partial<
              Record<"vibe-acp" | "antigravity", string>
            > = {};
            for (const row of rows) {
              if (
                row.harness_id === "vibe-acp" ||
                row.harness_id === "antigravity"
              ) {
                overrides[row.harness_id] = row.binary_path;
              }
            }
            return overrides;
          });

        const insertNoticeTurn = (input: {
          readonly workspaceId: string;
          readonly turnSeq: number;
          readonly blockSeq: number;
          readonly payload: Extract<BlockPayload, { kind: "notice" }>;
          readonly harnessId?: string | undefined;
        }): BlockWritten & { readonly turnId: string } => {
          const turnId = randomUUID();
          const blockId = randomUUID();
          const createdAt = nowIso();
          sqlite
            .prepare(
              "INSERT INTO turns (id, workspace_id, seq, status, harness_id, user_text, created_at, completed_at) VALUES (?, ?, ?, 'completed', ?, ?, ?, ?)"
            )
            .run(
              turnId,
              input.workspaceId,
              input.turnSeq,
              input.harnessId ?? null,
              input.payload.label,
              createdAt,
              createdAt
            );
          sqlite
            .prepare(
              "INSERT INTO blocks (id, turn_id, workspace_id, seq, kind, content_json, status, created_at, updated_at) VALUES (?, ?, ?, ?, 'notice', ?, 'settled', ?, ?)"
            )
            .run(
              blockId,
              turnId,
              input.workspaceId,
              input.blockSeq,
              JSON.stringify(input.payload),
              createdAt,
              createdAt
            );
          return { blockId, seq: input.blockSeq, turnId };
        };

        const recordHarnessSwitchNoticeBeforeTurn = (input: {
          readonly workspaceId: string;
          readonly targetTurnId: string;
          readonly toHarnessId: string;
          readonly labelForHarness: (harnessId: string) => string;
        }): Effect.Effect<
          | (BlockWritten & {
              readonly turnId: string;
              readonly fromHarnessId: string;
              readonly payload: Extract<BlockPayload, { kind: "notice" }>;
            })
          | null,
          HistoryError
        > =>
          Effect.gen(function* recordHarnessSwitchNoticeBeforeTurn() {
            yield* flush;
            return yield* runDb(() =>
              runTx(sqlite, () => {
                const targetRow = sqlite
                  .prepare(
                    "SELECT seq FROM turns WHERE id = ? AND workspace_id = ?"
                  )
                  .get(input.targetTurnId, input.workspaceId) as
                  | { seq: number }
                  | undefined;
                if (targetRow === undefined) {
                  return null;
                }
                const prevRow = sqlite
                  .prepare(
                    `SELECT harness_id FROM turns
                     WHERE workspace_id = ?
                       AND seq < ?
                       AND harness_id IS NOT NULL
                       AND EXISTS (
                         SELECT 1 FROM blocks b
                         WHERE b.turn_id = turns.id AND b.kind != 'notice'
                       )
                     ORDER BY seq DESC
                     LIMIT 1`
                  )
                  .get(input.workspaceId, targetRow.seq) as
                  | { harness_id: string }
                  | undefined;
                if (
                  prevRow === undefined ||
                  prevRow.harness_id === input.toHarnessId
                ) {
                  return null;
                }
                // Advance next_seq by 2 before shifting rows >= targetRow.seq so
                // future allocations remain strictly greater than all existing seqs.
                allocateSeq(input.workspaceId);
                allocateSeq(input.workspaceId);
                // Two-phase negation avoids colliding on unique (workspace_id, seq).
                sqlite
                  .prepare(
                    "UPDATE turns SET seq = -(seq + 2) WHERE workspace_id = ? AND seq >= ?"
                  )
                  .run(input.workspaceId, targetRow.seq);
                sqlite
                  .prepare(
                    "UPDATE turns SET seq = -seq WHERE workspace_id = ? AND seq < 0"
                  )
                  .run(input.workspaceId);
                sqlite
                  .prepare(
                    "UPDATE blocks SET seq = seq + 2 WHERE workspace_id = ? AND seq >= ?"
                  )
                  .run(input.workspaceId, targetRow.seq);
                const payload: Extract<BlockPayload, { kind: "notice" }> = {
                  kind: "notice",
                  label: `Switched from ${input.labelForHarness(prevRow.harness_id)} to ${input.labelForHarness(input.toHarnessId)}`,
                  tone: "info",
                };
                const written = insertNoticeTurn({
                  workspaceId: input.workspaceId,
                  turnSeq: targetRow.seq,
                  blockSeq: targetRow.seq + 1,
                  payload,
                  harnessId: input.toHarnessId,
                });
                return {
                  ...written,
                  fromHarnessId: prevRow.harness_id,
                  payload,
                };
              })
            );
          });

        const CONFIG_COLUMN_BY_ID: Record<string, string> = {
          model: "model_id",
          thinking: "thinking_level",
          thought_level: "thinking_level",
        };

        const getWorkspaceConfig = (
          workspaceId: string
        ): Effect.Effect<WorkspaceConfigPrefs | null, HistoryError> =>
          runDb(() => {
            const row = sqlite
              .prepare(
                "SELECT id, model_id, thinking_level FROM workspaces WHERE id = ?"
              )
              .get(workspaceId) as
              | {
                  id: string;
                  model_id: string | null;
                  thinking_level: string | null;
                }
              | undefined;
            if (row === undefined) {
              return null;
            }
            return {
              workspaceId: row.id,
              modelId: row.model_id,
              thinkingLevel: row.thinking_level,
            };
          });

        const setWorkspaceConfigPref = (input: {
          readonly workspaceId: string;
          readonly configId: string;
          readonly value: string;
        }): Effect.Effect<boolean, HistoryError> =>
          runDb(() => {
            const column = CONFIG_COLUMN_BY_ID[input.configId];
            if (column === undefined) {
              // Runtime-only config (e.g. permission mode): nothing to persist.
              return false;
            }
            const result = sqlite
              .prepare(
                `UPDATE workspaces SET ${column} = ?, updated_at = ? WHERE id = ?`
              )
              .run(input.value, nowIso(), input.workspaceId);
            return result.changes > 0;
          });

        const appendSettledBlock = (input: {
          readonly workspaceId: string;
          readonly turnId: string;
          readonly kind: BlockPayload["kind"];
          readonly payload: BlockPayload;
        }): Effect.Effect<BlockWritten, HistoryError> =>
          runDb(() => {
            const blockId = randomUUID();
            const seq = allocateSeq(input.workspaceId);
            const now = nowIso();
            sqlite
              .prepare(
                "INSERT INTO blocks (id, turn_id, workspace_id, seq, kind, content_json, status, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?, 'settled', ?, ?)"
              )
              .run(
                blockId,
                input.turnId,
                input.workspaceId,
                seq,
                input.kind,
                JSON.stringify(input.payload),
                now,
                now
              );
            return { blockId, seq };
          });

        const appendStandaloneNotice = (input: {
          readonly workspaceId: string;
          readonly payload: Extract<BlockPayload, { kind: "notice" }>;
          readonly harnessId?: string | undefined;
        }): Effect.Effect<
          BlockWritten & { readonly turnId: string },
          HistoryError
        > =>
          Effect.gen(function* appendStandaloneNotice() {
            yield* flush;
            return yield* runDb(() =>
              runTx(sqlite, () => {
                const maxTurn = sqlite
                  .prepare(
                    "SELECT COALESCE(MAX(seq), 0) AS max_seq FROM turns WHERE workspace_id = ?"
                  )
                  .get(input.workspaceId) as { max_seq: number };
                const blockSeq = allocateSeq(input.workspaceId);
                return insertNoticeTurn({
                  blockSeq,
                  harnessId: input.harnessId,
                  payload: input.payload,
                  turnSeq: maxTurn.max_seq + 1,
                  workspaceId: input.workspaceId,
                });
              })
            );
          });

        const markTurnDispatched = (
          turnId: string
        ): Effect.Effect<void, HistoryError> =>
          runDb(() => {
            sqlite
              .prepare(
                "UPDATE turns SET dispatched_at = COALESCE(dispatched_at, ?) WHERE id = ?"
              )
              .run(nowIso(), turnId);
          });

        const getWorkspaceHarnessSession = (
          workspaceId: string,
          harnessId: string
        ): Effect.Effect<WorkspaceHarnessSessionDto | null, HistoryError> =>
          runDb(() => harnessSessionStore.get(workspaceId, harnessId));

        const recordWorkspaceHarnessSessionOpened = (input: {
          readonly workspaceId: string;
          readonly harnessId: string;
          readonly harnessSessionId: string;
          readonly handoffPending: boolean;
        }): Effect.Effect<void, HistoryError> =>
          runDb(() => harnessSessionStore.recordOpened(input));

        const markWorkspaceHarnessSessionDelivered = (input: {
          readonly workspaceId: string;
          readonly harnessId: string;
          readonly harnessSessionId: string;
          readonly turnId: string;
        }): Effect.Effect<void, HistoryError> =>
          runDb(() => harnessSessionStore.markDelivered(input));

        const clearWorkspaceHarnessSession = (
          workspaceId: string,
          harnessId: string
        ): Effect.Effect<void, HistoryError> =>
          runDb(() => harnessSessionStore.clear(workspaceId, harnessId));

        const recordInterruptedBackgroundWork = (input: {
          readonly workspaceId: string;
          readonly entries: readonly InterruptedBackgroundEntry[];
        }): Effect.Effect<void, HistoryError> =>
          runDb(() =>
            interruptedBackground.merge(input.workspaceId, input.entries)
          );

        const buildHandoffSummary = (
          workspaceId: string,
          excludeTurnId: string,
          limitOrOptions?: number | HandoffSummaryOptions
        ): Effect.Effect<string | null, HistoryError> =>
          Effect.gen(function* buildHandoffSummary() {
            const summaryOptions: HandoffSummaryOptions =
              typeof limitOrOptions === "number"
                ? { limit: limitOrOptions }
                : (limitOrOptions ?? {});
            const limit = summaryOptions.limit ?? DEFAULT_HANDOFF_TURNS;
            const { afterSeq } = summaryOptions;
            const includeBackgroundNote =
              summaryOptions.includeBackgroundNote ?? true;
            yield* flush;
            // Consume any recorded interrupted/cancelled background work
            // unless explicitly omitted (e.g. secondary delta-only query).
            const backgroundNote = includeBackgroundNote
              ? yield* runDb(() =>
                  interruptedBackground.consumeNote(workspaceId)
                )
              : "";
            const turnRows = yield* runDb(
              () =>
                sqlite
                  .prepare(
                    `SELECT id, user_text FROM turns
                   WHERE workspace_id = ? AND id != ?
                     ${afterSeq === undefined ? "" : "AND seq > ?"}
                     AND NOT (status = 'cancelled' AND dispatched_at IS NULL)
                     AND EXISTS (
                       SELECT 1 FROM blocks b
                       WHERE b.turn_id = turns.id AND b.kind != 'notice'
                     )
                   ORDER BY seq DESC
                   LIMIT ?`
                  )
                  .all(
                    ...(afterSeq === undefined
                      ? [workspaceId, excludeTurnId, limit]
                      : [workspaceId, excludeTurnId, afterSeq, limit])
                  ) as {
                  id: string;
                  user_text: string;
                }[]
            );
            if (turnRows.length === 0) {
              return backgroundNote.length > 0 ? backgroundNote : null;
            }
            const blockRows = yield* runDb(() =>
              db
                .select()
                .from(blocks)
                .where(
                  inArray(
                    blocks.turnId,
                    turnRows.map((r) => r.id)
                  )
                )
                .orderBy(asc(blocks.seq))
                .all()
            );
            const blocksByTurn = new Map<string, BlockDto[]>();
            for (const row of blockRows) {
              const list = blocksByTurn.get(row.turnId) ?? [];
              list.push(toBlockDto(row));
              blocksByTurn.set(row.turnId, list);
            }
            const formattedNewestFirst = turnRows.map((row) =>
              formatHandoffTurn(row.user_text, blocksByTurn.get(row.id) ?? [])
            );
            const noteReservation =
              backgroundNote.length > 0 ? backgroundNote.length + 5 : 0;
            const selected = selectHandoffTurnsNewestFirst(
              formattedNewestFirst,
              Math.max(512, MAX_HANDOFF_CHARS - noteReservation)
            );
            return appendHandoffNote(selected, backgroundNote);
          });

        const toQueuedMessageDto = (
          row: typeof queuedMessages.$inferSelect
        ): QueuedMessageDto => ({
          id: row.id,
          workspaceId: row.workspaceId,
          position: row.position,
          text: row.text,
          createdAt: row.createdAt,
        });

        const resequenceQueue = (workspaceId: string): void => {
          const rows = sqlite
            .prepare(
              "SELECT id FROM queued_messages WHERE workspace_id = ? ORDER BY position"
            )
            .all(workspaceId) as { id: string }[];
          for (const [idx, row] of rows.entries()) {
            sqlite
              .prepare("UPDATE queued_messages SET position = ? WHERE id = ?")
              .run(idx + 1, row.id);
          }
        };

        const enqueueQueuedMessage = (input: {
          readonly workspaceId: string;
          readonly text: string;
        }): Effect.Effect<QueuedMessageDto, HistoryError> =>
          runDb(() =>
            runTx(sqlite, (): QueuedMessageDto => {
              const id = randomUUID();
              const maxRow = sqlite
                .prepare(
                  "SELECT MAX(position) AS max_position FROM queued_messages WHERE workspace_id = ?"
                )
                .get(input.workspaceId) as
                | { max_position: number | null }
                | undefined;
              const position = (maxRow?.max_position ?? 0) + 1;
              const now = nowIso();
              sqlite
                .prepare(
                  "INSERT INTO queued_messages (id, workspace_id, position, text, created_at) VALUES (?, ?, ?, ?, ?)"
                )
                .run(id, input.workspaceId, position, input.text, now);
              return {
                id,
                workspaceId: input.workspaceId,
                position,
                text: input.text,
                createdAt: now,
              };
            })
          );

        const listQueuedMessages = (
          workspaceId: string
        ): Effect.Effect<readonly QueuedMessageDto[], HistoryError> =>
          runDb(() =>
            db
              .select()
              .from(queuedMessages)
              .where(eq(queuedMessages.workspaceId, workspaceId))
              .orderBy(asc(queuedMessages.position))
              .all()
              .map(toQueuedMessageDto)
          );

        const editQueuedMessage = (input: {
          readonly messageId: string;
          readonly text: string;
        }): Effect.Effect<string | null, HistoryError> =>
          runDb(() => {
            const result = sqlite
              .prepare(
                "UPDATE queued_messages SET text = ? WHERE id = ? RETURNING workspace_id"
              )
              .get(input.text, input.messageId) as
              | { workspace_id: string }
              | undefined;
            return result?.workspace_id ?? null;
          });

        const deleteQueuedMessage = (
          messageId: string
        ): Effect.Effect<string | null, HistoryError> =>
          runDb(() =>
            runTx(sqlite, (): string | null => {
              const row = sqlite
                .prepare(
                  "SELECT workspace_id, position FROM queued_messages WHERE id = ?"
                )
                .get(messageId) as
                | { workspace_id: string; position: number }
                | undefined;
              if (row === undefined) {
                return null;
              }
              sqlite
                .prepare("DELETE FROM queued_messages WHERE id = ?")
                .run(messageId);
              resequenceQueue(row.workspace_id);
              return row.workspace_id;
            })
          );

        const takeQueuedMessage = (
          workspaceId: string,
          messageId?: string
        ): Effect.Effect<QueuedMessageDto | null, HistoryError> =>
          runDb(() =>
            runTx(sqlite, (): QueuedMessageDto | null => {
              const row = (
                messageId === undefined
                  ? sqlite
                      .prepare(
                        "SELECT * FROM queued_messages WHERE workspace_id = ? ORDER BY position LIMIT 1"
                      )
                      .get(workspaceId)
                  : sqlite
                      .prepare(
                        "SELECT * FROM queued_messages WHERE workspace_id = ? AND id = ?"
                      )
                      .get(workspaceId, messageId)
              ) as typeof queuedMessages.$inferSelect | undefined;
              if (row === undefined) {
                return null;
              }
              sqlite
                .prepare("DELETE FROM queued_messages WHERE id = ?")
                .run(row.id);
              resequenceQueue(workspaceId);
              return toQueuedMessageDto(row);
            })
          );

        const listInterruptedWorkspaces = (): Effect.Effect<
          readonly InterruptedWorkspaceDto[],
          HistoryError
        > =>
          runDb(() => {
            const rows = sqlite
              .prepare(
                `SELECT t.id AS turn_id, t.workspace_id, t.seq, t.user_text, w.name AS workspace_name
                 FROM turns t
                 JOIN workspaces w ON w.id = t.workspace_id
                 LEFT JOIN (${RESUMABLE_REVIEWS_SQL}) review ON review.workspace_id = w.id
                 WHERE t.id = review.turn_id
                   OR (review.turn_id IS NULL AND t.status = 'interrupted'
                       AND t.verify_round IS NULL AND t.id NOT LIKE 'review:%'
                       AND t.seq = (SELECT MAX(seq) FROM turns WHERE workspace_id = w.id))
                 ORDER BY t.seq`
              )
              .all() as {
              turn_id: string;
              workspace_id: string;
              seq: number;
              user_text: string;
              workspace_name: string;
            }[];
            return rows.map((row) => ({
              turnId: row.turn_id,
              workspaceId: row.workspace_id,
              seq: row.seq,
              userText: row.user_text,
              workspaceName: row.workspace_name,
            }));
          });

        const toProjectDto = (
          row: typeof projects.$inferSelect
        ): ProjectDto => ({
          id: row.id,
          name: row.name,
          rootPath: row.rootPath,
          defaultBranch: row.defaultBranch ?? null,
          createdAt: row.createdAt,
          updatedAt: row.updatedAt,
        });

        const toWorkspaceRowDto = (
          row: typeof workspaces.$inferSelect
        ): WorkspaceRowDto => ({
          id: row.id,
          projectId: row.projectId,
          kind: row.kind,
          name: row.name,
          status: row.status,
          branch: row.branch ?? null,
          worktreePath: row.worktreePath ?? null,
          phase: row.phase,
          workflow: row.workflow ?? "full",
          baseBranch: row.baseBranch ?? null,
          goal: row.goal ?? null,
          specSummary: row.specSummary ?? null,
          verifyRound: row.verifyRound,
          pendingApproval: parseApproval(row.pendingApprovalJson),
          overridesProfile: row.overridesProfile === 1,
        });

        const workspacesByProject = (): Map<string, WorkspaceRowDto[]> => {
          const rows = db
            .select()
            .from(workspaces)
            .orderBy(asc(workspaces.createdAt))
            .all();
          const grouped = new Map<string, WorkspaceRowDto[]>();
          for (const row of rows) {
            const list = grouped.get(row.projectId) ?? [];
            list.push(toWorkspaceRowDto(row));
            grouped.set(row.projectId, list);
          }
          return grouped;
        };

        const readProject = (
          row: typeof projects.$inferSelect
        ): ProjectWithWorkspacesDto => ({
          ...toProjectDto(row),
          workspaces: workspacesByProject().get(row.id) ?? [],
        });

        const listProjects = (): Effect.Effect<
          readonly ProjectWithWorkspacesDto[],
          HistoryError
        > =>
          runDb(() =>
            db
              .select()
              .from(projects)
              .orderBy(asc(projects.createdAt))
              .all()
              .map(readProject)
          );

        const getProjectByRootPath = (
          rootPath: string
        ): Effect.Effect<ProjectWithWorkspacesDto | null, HistoryError> =>
          runDb(() => {
            const row = db
              .select()
              .from(projects)
              .where(eq(projects.rootPath, rootPath))
              .get();
            return row === undefined ? null : readProject(row);
          });

        // Project ids slug the registered folder name; collisions get -2, -3…
        const slugifyProjectId = (candidate: string): string =>
          candidate
            .toLowerCase()
            .replaceAll(/[^a-z0-9]+/gu, "-")
            .replaceAll(/^-+|-+$/gu, "")
            .slice(0, 48) || "project";

        const allocateProjectId = (base: string): string => {
          let candidate = base;
          let suffix = 1;
          while (
            sqlite
              .prepare("SELECT 1 FROM projects WHERE id = ?")
              .get(candidate) !== undefined
          ) {
            suffix += 1;
            candidate = `${base}-${suffix}`;
          }
          return candidate;
        };

        const createProject = (input: {
          readonly rootPath: string;
          readonly name?: string | undefined;
          readonly defaultBranch?: string | null | undefined;
        }): Effect.Effect<ProjectWithWorkspacesDto, HistoryError> =>
          runDb(() =>
            runTx(sqlite, (): ProjectWithWorkspacesDto => {
              const existing = sqlite
                .prepare("SELECT * FROM projects WHERE root_path = ?")
                .get(input.rootPath) as
                | typeof projects.$inferSelect
                | undefined;
              if (existing !== undefined) {
                return readProject(existing);
              }
              const id = allocateProjectId(
                slugifyProjectId(input.name ?? path.basename(input.rootPath))
              );
              const now = nowIso();
              sqlite
                .prepare(
                  "INSERT INTO projects (id, name, root_path, default_branch, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)"
                )
                .run(
                  id,
                  input.name?.trim() || path.basename(input.rootPath),
                  input.rootPath,
                  input.defaultBranch ?? null,
                  now,
                  now
                );
              // Every project starts with its pinned Plan workspace rooted at
              // the project folder itself.
              sqlite
                .prepare(
                  "INSERT INTO workspaces (id, project_id, kind, name, worktree_path, phase) VALUES (?, ?, 'plan', 'Plan', ?, 'done')"
                )
                .run(planWorkspaceId(id), id, input.rootPath);
              const row = db
                .select()
                .from(projects)
                .where(eq(projects.id, id))
                .get();
              if (!row) {
                throw new Error(`project ${id} vanished after insert`);
              }
              return readProject(row);
            })
          );

        const deleteProject = (
          projectId: string
        ): Effect.Effect<readonly string[], HistoryError> =>
          runDb(() =>
            runTx(sqlite, (): readonly string[] => {
              const rows = sqlite
                .prepare("SELECT id FROM workspaces WHERE project_id = ?")
                .all(projectId) as { id: string }[];
              const result = sqlite
                .prepare("DELETE FROM projects WHERE id = ?")
                .run(projectId);
              return result.changes === 0 ? [] : rows.map((row) => row.id);
            })
          );

        const getWorkspaceLocation = (
          workspaceId: string
        ): Effect.Effect<WorkspaceLocation | null, HistoryError> =>
          runDb(() => {
            const row = sqlite
              .prepare(
                `SELECT w.id, w.project_id, w.kind, w.worktree_path, p.root_path
                 FROM workspaces w
                 LEFT JOIN projects p ON p.id = w.project_id
                 WHERE w.id = ?`
              )
              .get(workspaceId) as
              | {
                  id: string;
                  project_id: string;
                  kind: WorkspaceKind;
                  worktree_path: string | null;
                  root_path: string | null;
                }
              | undefined;
            if (row === undefined) {
              return null;
            }
            return {
              workspaceId: row.id,
              projectId: row.project_id,
              kind: row.kind,
              cwd: resolveWorkspaceCwd(row.worktree_path, row.root_path),
            };
          });

        // Drizzle maps snake_case columns onto the camelCase schema fields;
        // raw `DatabaseSync` rows would silently read `undefined` here.
        const selectWorkspace = (workspaceId: string) =>
          db
            .select()
            .from(workspaces)
            .where(eq(workspaces.id, workspaceId))
            .get();

        const getWorkspaceRow = (
          workspaceId: string
        ): Effect.Effect<WorkspaceRowDto | null, HistoryError> =>
          runDb(() => {
            const row = selectWorkspace(workspaceId);
            return row === undefined ? null : toWorkspaceRowDto(row);
          });

        const getWorkspaceParentId = (
          workspaceId: string
        ): Effect.Effect<string | null, HistoryError> =>
          runDb(() => selectWorkspace(workspaceId)?.parentWorkspaceId ?? null);

        const listProjectWorkspaces = (
          projectId: string
        ): Effect.Effect<readonly WorkspaceRowDto[], HistoryError> =>
          runDb(
            () =>
              workspacesByProject().get(projectId) ?? ([] as WorkspaceRowDto[])
          );

        const createMissionRow = (
          input: MissionRowCreate
        ): Effect.Effect<WorkspaceRowDto, HistoryError> =>
          runDb(() =>
            runTx(sqlite, (): WorkspaceRowDto => {
              const now = nowIso();
              sqlite
                .prepare(
                  `INSERT INTO workspaces
                     (id, project_id, kind, name, branch, base_branch, worktree_path,
                      status, phase, workflow, goal, harness_id, model_id, thinking_level,
                      overrides_profile, verify_round, created_at, updated_at)
                   VALUES (?, ?, 'mission', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 0, ?, ?)`
                )
                .run(
                  input.workspaceId,
                  input.projectId,
                  input.name,
                  input.branch,
                  input.baseBranch,
                  input.worktreePath,
                  input.status,
                  input.phase,
                  input.workflow ?? "full",
                  input.goal,
                  input.harnessId ?? "vibe-acp",
                  input.modelId ?? null,
                  input.thinkingLevel ?? null,
                  input.overridesProfile === true ? 1 : 0,
                  now,
                  now
                );
              const row = selectWorkspace(input.workspaceId);
              if (row === undefined) {
                throw new Error(`workspace ${input.workspaceId} vanished`);
              }
              return toWorkspaceRowDto(row);
            })
          );

        const updateMissionRow = (
          input: MissionRowUpdate
        ): Effect.Effect<WorkspaceRowDto | null, HistoryError> =>
          runDb(() =>
            runTx(sqlite, (): WorkspaceRowDto | null => {
              const assignments: string[] = [];
              const values: (string | number | null)[] = [];
              const assign = (
                column: string,
                value: string | number | null
              ): void => {
                assignments.push(`${column} = ?`);
                values.push(value);
              };
              if (input.status !== undefined) {
                assign("status", input.status);
              }
              if (input.phase !== undefined) {
                assign("phase", input.phase);
              }
              if (input.workflow !== undefined) {
                assign("workflow", input.workflow);
              }
              if (input.branch !== undefined) {
                assign("branch", input.branch);
              }
              if (input.worktreePath !== undefined) {
                assign("worktree_path", input.worktreePath);
              }
              if (input.specSummary !== undefined) {
                assign("spec_summary", input.specSummary);
              }
              if (input.verifyRound !== undefined) {
                assign("verify_round", input.verifyRound);
              }
              if (input.pendingApproval !== undefined) {
                assign(
                  "pending_approval_json",
                  input.pendingApproval === null
                    ? null
                    : JSON.stringify(input.pendingApproval)
                );
              }
              if (input.pendingMaxBuild !== undefined) {
                assign(
                  "pending_max_build_json",
                  input.pendingMaxBuild === null
                    ? null
                    : JSON.stringify(input.pendingMaxBuild)
                );
              }
              assign("updated_at", nowIso());
              const result = sqlite
                .prepare(
                  `UPDATE workspaces SET ${assignments.join(", ")} WHERE id = ?`
                )
                .run(...values, input.workspaceId);
              if (result.changes === 0) {
                return null;
              }
              const row = selectWorkspace(input.workspaceId);
              return row === undefined ? null : toWorkspaceRowDto(row);
            })
          );

        const getProjectById = (
          projectId: string
        ): Effect.Effect<ProjectWithWorkspacesDto | null, HistoryError> =>
          runDb(() => {
            const row = db
              .select()
              .from(projects)
              .where(eq(projects.id, projectId))
              .get();
            return row === undefined ? null : readProject(row);
          });

        const getPendingMaxBuild = (
          workspaceId: string
        ): Effect.Effect<PendingMaxBuildPlan | null, HistoryError> =>
          runDb(() =>
            parsePendingMaxBuild(
              selectWorkspace(workspaceId)?.pendingMaxBuildJson ?? null
            )
          );

        const enqueuePlanProgressUpdate = (input: {
          readonly projectId: string;
          readonly missionId: string;
          readonly digest: MissionProgressDigest;
        }): Effect.Effect<void, HistoryError> =>
          runDb(() => {
            sqlite
              .prepare(
                `INSERT INTO plan_progress_updates
                   (id, project_id, mission_id, payload_json, created_at, delivered_turn_id)
                 VALUES (?, ?, ?, ?, ?, NULL)`
              )
              .run(
                randomUUID(),
                input.projectId,
                input.missionId,
                JSON.stringify(input.digest),
                input.digest.completedAt.length > 0
                  ? input.digest.completedAt
                  : nowIso()
              );
          });

        const listUndeliveredPlanProgressUpdates = (
          projectId: string
        ): Effect.Effect<
          readonly (MissionProgressDigest & { readonly id: string })[],
          HistoryError
        > =>
          runDb(() =>
            db
              .select()
              .from(planProgressUpdates)
              .where(
                and(
                  eq(planProgressUpdates.projectId, projectId),
                  isNull(planProgressUpdates.deliveredTurnId)
                )
              )
              .orderBy(asc(planProgressUpdates.createdAt))
              .all()
              .flatMap((row) => {
                const digest = parseMissionProgressDigest(row.payloadJson);
                return digest === null ? [] : [{ ...digest, id: row.id }];
              })
          );

        const listRecentPlanProgressUpdates = (
          projectId: string,
          limit: number
        ): Effect.Effect<readonly MissionProgressDigest[], HistoryError> =>
          runDb(() =>
            db
              .select()
              .from(planProgressUpdates)
              .where(eq(planProgressUpdates.projectId, projectId))
              .orderBy(desc(planProgressUpdates.createdAt))
              .limit(Math.max(0, limit))
              .all()
              .flatMap((row) => {
                const digest = parseMissionProgressDigest(row.payloadJson);
                return digest === null ? [] : [digest];
              })
              .reverse()
          );

        const markPlanProgressUpdatesDelivered = (
          ids: readonly string[],
          turnId: string
        ): Effect.Effect<void, HistoryError> =>
          runDb(() => {
            if (ids.length === 0) {
              return;
            }
            sqlite
              .prepare(
                `UPDATE plan_progress_updates SET delivered_turn_id = ?
                 WHERE id IN (${ids.map(() => "?").join(", ")})`
              )
              .run(turnId, ...ids);
          });

        return {
          orchestrationDb: { db, sqlite },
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
          getWorkspaceSession,
          setWorkspaceSession,
          setTurnHarnessSession,
          getWorkspaceConfig,
          setWorkspaceConfigPref,
          appendSettledBlock,
          appendStandaloneNotice,
          buildHandoffSummary,
          markTurnDispatched,
          getWorkspaceHarnessSession,
          recordWorkspaceHarnessSessionOpened,
          markWorkspaceHarnessSessionDelivered,
          clearWorkspaceHarnessSession,
          recordInterruptedBackgroundWork,
          enqueueQueuedMessage,
          listQueuedMessages,
          editQueuedMessage,
          deleteQueuedMessage,
          takeQueuedMessage,
          listInterruptedWorkspaces,
          listProjects,
          getProjectByRootPath,
          createProject,
          deleteProject,
          getWorkspaceLocation,
          getWorkspaceRow,
          getWorkspaceParentId,
          listProjectWorkspaces,
          createMissionRow,
          updateMissionRow,
          getPendingMaxBuild,
          getProjectById,
          getWorkspacePermissionMode,
          setWorkspacePermissionMode,
          harnessBinaryOverrides,
          recordHarnessSwitchNoticeBeforeTurn,
          // Profiles / app settings / harness settings share one SQLite repo
          // (`history/profiles-store.ts`) so this layer stays a thin shell.
          listProfiles: () => runDb(() => profileStore.listProfiles()),
          getProfile: (profileId: string) =>
            runDb(() => profileStore.getProfile(profileId)),
          getActiveProfile: () => runDb(() => profileStore.getActiveProfile()),
          setActiveProfileId: (profileId: string) =>
            runDb(() => profileStore.setActiveProfileId(profileId)),
          createProfile: (input) =>
            runDb(() => profileStore.createProfile(input)),
          updateProfile: (input) =>
            runDb(() => profileStore.updateProfile(input)),
          deleteProfile: (profileId: string) =>
            runDb(() => profileStore.deleteProfile(profileId)),
          harnessSettings: () => runDb(() => profileStore.harnessSettings()),
          setHarnessBinaryPath: (input) =>
            runDb(() => profileStore.setHarnessBinaryPath(input)),
          setHarnessCatalog: (input) =>
            runDb(() => profileStore.setHarnessCatalog(input)),
          getWorkspaceOverridesProfile: (workspaceId: string) =>
            runDb(() => profileStore.getWorkspaceOverridesProfile(workspaceId)),
          setWorkspaceOverridesProfile: (input) =>
            runDb(() => profileStore.setWorkspaceOverridesProfile(input)),
          setWorkspaceRoleConfig: (input) =>
            runDb(() => profileStore.setWorkspaceRoleConfig(input)),
          listRegisteredProviders: () =>
            runDb(() => profileStore.listRegisteredProviders()),
          upsertRegisteredProvider: (spec) =>
            runDb(() => profileStore.upsertRegisteredProvider(spec)),
          deleteRegisteredProvider: (providerId) =>
            runDb(() => profileStore.deleteRegisteredProvider(providerId)),
          enqueuePlanProgressUpdate,
          listUndeliveredPlanProgressUpdates,
          listRecentPlanProgressUpdates,
          markPlanProgressUpdatesDelivered,
          flush,
        };
      })
    );
}
