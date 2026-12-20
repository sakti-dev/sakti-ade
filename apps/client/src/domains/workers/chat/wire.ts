import { bounded, list, nonblank, record, uuid, selection } from "~/domains/mission/wire";
import type { ChatActivity } from "~/contracts/chat";
import type { AgentSelection } from "~/contracts/agent-selection";
import { isChatActivity } from "~/domains/chat/activity-wire";

export type WorkerTarget = { mission: string; build: string; slice: string; attempt: string };
export type WorkerMessage = {
  sequence: number;
  attempt_id: string;
  request_id: string;
  text: string;
  status: "queued" | "dispatching" | "replied" | "undelivered" | "uncertain" | "failed";
  reply_generation: number | null;
  selection?: AgentSelection;
};
export type WorkerReply = {
  generation: number;
  operation_id?: string;
  message_sequence: number | null;
  text: string;
  running: boolean;
  error_code: string | null;
  activity?: ChatActivity;
  model_change?: { from: AgentSelection; to: AgentSelection };
};
export type WorkerSnapshot = {
  can_send: boolean;
  chat_state: "open" | "closing" | "closed" | null;
  messages: WorkerMessage[];
  replies: WorkerReply[];
  next_message_cursor: number | null;
  next_reply_cursor: number | null;
  user_control?: WorkerUserControl;
  selection?: AgentSelection;
};

type WorkerUserControl = {
  state: "available" | "stopping" | "stopped" | "stop_unconfirmed";
  can_stop: boolean;
  can_resume: boolean;
  can_request_help?: boolean;
  help_requested?: boolean;
};

function userControl(value: unknown): value is WorkerUserControl {
  return (
    record(value) &&
    (value.state === "available" ||
      value.state === "stopping" ||
      value.state === "stopped" ||
      value.state === "stop_unconfirmed") &&
    typeof value.can_stop === "boolean" &&
    typeof value.can_resume === "boolean" &&
    (value.can_request_help === undefined || typeof value.can_request_help === "boolean") &&
    (value.help_requested === undefined || typeof value.help_requested === "boolean")
  );
}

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
    (value.selection === undefined || selection(value.selection)) &&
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
    (value.operation_id === undefined || uuid(value.operation_id)) &&
    nullableCounter(value.message_sequence) &&
    bounded(value.text, 32768) &&
    typeof value.running === "boolean" &&
    nullableCode(value.error_code) &&
    (value.model_change === undefined ||
      (record(value.model_change) &&
        selection(value.model_change.from) &&
        selection(value.model_change.to))) &&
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
    (value.user_control !== undefined && !userControl(value.user_control)) ||
    (value.selection !== undefined && !selection(value.selection)) ||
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
    user_control: value.user_control,
    selection: value.selection,
    chat_state: value.chat_state,
    messages: value.messages,
    replies: value.replies,
    next_message_cursor: value.next_message_cursor,
    next_reply_cursor: value.next_reply_cursor,
  };
}
