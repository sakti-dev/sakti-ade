import { bounded, list, nonblank, record, uuid } from "~/domains/mission/wire";
import type { ChatActivity } from "~/contracts/chat";
import { isChatActivity } from "~/domains/chat/activity-wire";

export type WorkerTarget = { mission: string; build: string; slice: string; attempt: string };
export type WorkerMessage = {
  sequence: number;
  attempt_id: string;
  request_id: string;
  text: string;
  status: "queued" | "dispatching" | "replied" | "undelivered" | "uncertain" | "failed";
  reply_generation: number | null;
};
export type WorkerReply = {
  generation: number;
  message_sequence: number | null;
  text: string;
  running: boolean;
  error_code: string | null;
  activity?: ChatActivity;
};
export type WorkerSnapshot = {
  can_send: boolean;
  chat_state: "open" | "closing" | "closed" | null;
  messages: WorkerMessage[];
  replies: WorkerReply[];
  next_message_cursor: number | null;
  next_reply_cursor: number | null;
};

export type AttemptEntry = {
  attempt_id: string;
  preparation_state: string | null;
  worker_state: string | null;
  integrated: boolean;
};

export const sliceId = (value: unknown): value is string =>
  typeof value === "string" && /^[a-zA-Z0-9_-]{1,64}$/.test(value);

const positive = (n: unknown): n is number =>
  typeof n === "number" && Number.isSafeInteger(n) && n > 0;

const nullableCounter = (n: unknown): n is number | null => n === null || positive(n);
const nullableCode = (x: unknown): x is string | null =>
  x === null || (typeof x === "string" && /^[a-z_]{1,64}$/.test(x));

export function isWorkerMessage(value: unknown, attempt: string): value is WorkerMessage {
  return (
    record(value) &&
    value.attempt_id === attempt &&
    uuid(value.request_id) &&
    positive(value.sequence) &&
    nonblank(value.text, 8192) &&
    !value.text.includes("\0") &&
    (value.status === "queued" ||
      value.status === "dispatching" ||
      value.status === "replied" ||
      value.status === "undelivered" ||
      value.status === "uncertain" ||
      value.status === "failed") &&
    nullableCounter(value.reply_generation)
  );
}

function isWorkerReply(value: unknown): value is WorkerReply {
  return (
    record(value) &&
    positive(value.generation) &&
    nullableCounter(value.message_sequence) &&
    bounded(value.text, 32768) &&
    typeof value.running === "boolean" &&
    nullableCode(value.error_code) &&
    (value.activity === undefined || isChatActivity(value.activity))
  );
}

function scope(
  value: unknown,
  target: Omit<WorkerTarget, "attempt">,
): value is Record<string, unknown> {
  return (
    record(value) &&
    value.mission_id === target.mission &&
    value.build_id === target.build &&
    value.slice_id === target.slice
  );
}

function increasing<T>(rows: T[], after: number, next: number | null, key: (row: T) => number) {
  return (
    rows.every((row, i) => key(row) > (i === 0 ? after : key(rows[i - 1]))) &&
    (next === null || (rows.length === 25 && next === key(rows[rows.length - 1])))
  );
}

export function workerPage(
  value: unknown,
  target: WorkerTarget,
  afterMessage: number,
  afterReply: number,
): WorkerSnapshot {
  if (
    !scope(value, target) ||
    value.attempt_id !== target.attempt ||
    typeof value.can_send !== "boolean" ||
    !(
      value.chat_state === null ||
      value.chat_state === "open" ||
      value.chat_state === "closing" ||
      value.chat_state === "closed"
    ) ||
    (value.can_send && (value.chat_state === "closed" || value.chat_state === "closing")) ||
    !list(value.messages, 25, (item): item is WorkerMessage =>
      isWorkerMessage(item, target.attempt),
    ) ||
    !list(value.replies, 25, isWorkerReply) ||
    !nullableCounter(value.next_message_cursor) ||
    !nullableCounter(value.next_reply_cursor) ||
    !increasing(value.messages, afterMessage, value.next_message_cursor, (row) => row.sequence) ||
    !increasing(value.replies, afterReply, value.next_reply_cursor, (row) => row.generation)
  )
    throw new Error("Invalid Worker transcript");
  return {
    can_send: value.can_send,
    chat_state: value.chat_state,
    messages: value.messages,
    replies: value.replies,
    next_message_cursor: value.next_message_cursor,
    next_reply_cursor: value.next_reply_cursor,
  };
}

function isAttempt(x: unknown): x is AttemptEntry {
  return (
    record(x) &&
    uuid(x.attempt_id) &&
    nullableCode(x.preparation_state) &&
    nullableCode(x.worker_state) &&
    typeof x.integrated === "boolean"
  );
}

export function attemptPage(value: unknown, target: Omit<WorkerTarget, "attempt">) {
  if (
    !scope(value, target) ||
    !(value.current === null || isAttempt(value.current)) ||
    !list(value.previous, 25, isAttempt) ||
    !(value.next_cursor === null || uuid(value.next_cursor)) ||
    (value.next_cursor !== null && value.previous.at(-1)?.attempt_id !== value.next_cursor) ||
    new Set(value.previous.map((entry) => entry.attempt_id)).size !== value.previous.length ||
    value.previous.some(
      (entry) => entry.attempt_id === (isAttempt(value.current) ? value.current.attempt_id : null),
    )
  )
    throw new Error("Invalid Worker attempt history");
  return { current: value.current, previous: value.previous, next: value.next_cursor };
}
