import type { ChatToolActivity, ExploreRun } from "~/contracts/chat";
import { isChatActivity } from "./activity-wire";

export type StreamScope = "plan" | "onboarding" | "specify" | "worker" | "verify" | "subagent";
export type StreamTarget = { scope: StreamScope; id: string };

export type ScriptReceipt = {
  script_id: string;
  label?: string;
  code: string;
  status: string;
  console_output?: string;
  return_preview?: string;
  error_message?: string;
  paused_line?: number;
};

export type Approval = {
  approval_id: string;
  title: string;
  summary: string;
  tool_name?: string;
  command?: string;
  cwd?: string;
  path?: string;
  diff_preview?: string;
  can_switch_mode: boolean;
  can_approve_for_session?: boolean;
  status: string;
};

type Event =
  | { type: "turn_started" }
  | { type: "index_preparing" | "index_ready" }
  | {
      type: "retry_waiting";
      owner: "host" | "provider";
      attempt: number;
      limit: number | null;
      delay_ms: number | null;
    }
  | { type: "retry_finished" }
  | { type: "text_delta" | "thinking_delta"; delta: string }
  | { type: "tool_started" | "tool_updated" | "tool_finished"; tool: ChatToolActivity }
  | { type: "tool_dispatched" | "tool_session_approved"; ordinal: number }
  | { type: "script_updated"; script: ScriptReceipt }
  | { type: "subagent_updated"; run: ExploreRun; ordinal?: number }
  | { type: "approval_pending"; approval: Approval; ordinal?: number }
  | { type: "approval_resolved"; approval_id: string; status: string }
  | { type: "turn_finished"; status: string; error?: string | null; error_detail?: string | null }
  | { type: "resync_required" };

export type StreamFrame = StreamTarget & {
  seq: number;
  turn_id: string;
  ts_ms: number;
  event: Event;
};

export function pendingApprovalIds(frames: readonly StreamFrame[] | undefined) {
  const pending = new Set<string>();
  for (const { event } of frames ?? []) {
    if (event.type === "turn_finished") return [];
    if (event.type === "approval_pending" && event.approval.status === "pending")
      pending.add(event.approval.approval_id);
    if (event.type === "approval_resolved") pending.delete(event.approval_id);
  }
  return [...pending];
}

export function record(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function counter(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

const text = (value: unknown, max = 65536): value is string =>
  typeof value === "string" && value.length <= max;
const optionalText = (value: unknown) => value === undefined || text(value);
const ordinal = (value: unknown) => counter(value) && value > 0 && value <= 512;

function eventMatches(event: Record<string, unknown>, target: StreamTarget, turnId: string) {
  switch (event.type) {
    case "turn_started":
    case "index_preparing":
    case "index_ready":
    case "retry_finished":
      return true;
    case "retry_waiting":
      return (
        (event.owner === "host" || event.owner === "provider") &&
        ordinal(event.attempt) &&
        (event.limit === null || ordinal(event.limit)) &&
        (event.delay_ms === null || counter(event.delay_ms))
      );
    case "text_delta":
    case "thinking_delta":
      return text(event.delta);
    case "tool_started":
    case "tool_updated":
    case "tool_finished":
      return (
        isChatActivity({ started_ms: 0, ended_ms: null, calls: [event.tool], truncated: false }) &&
        record(event.tool) &&
        [
          event.tool.parent_script_id,
          event.tool.project,
          event.tool.detail_preview,
          event.tool.target_summary,
        ].every(optionalText) &&
        (event.tool.duration_ms === undefined || counter(event.tool.duration_ms))
      );
    case "tool_session_approved":
    case "tool_dispatched":
      return ordinal(event.ordinal);
    case "script_updated": {
      const script = event.script;
      return (
        record(script) &&
        text(script.script_id, 128) &&
        text(script.code) &&
        text(script.status, 32) &&
        [script.label, script.console_output, script.return_preview, script.error_message].every(
          optionalText,
        ) &&
        (script.paused_line === undefined || counter(script.paused_line))
      );
    }
    case "subagent_updated":
      return (
        (event.ordinal === undefined || ordinal(event.ordinal)) &&
        isChatActivity({
          started_ms: 0,
          ended_ms: null,
          truncated: false,
          calls: [
            {
              ordinal: 1,
              kind: "other",
              name: "delegate_subagent",
              path: null,
              status: "running",
              explore_run: event.run,
            },
          ],
        })
      );
    case "approval_pending": {
      const approval = event.approval;
      return (
        record(approval) &&
        text(approval.approval_id, 128) &&
        approval.scope === target.scope &&
        approval.conversation_id === target.id &&
        approval.turn_id === turnId &&
        approval.status === "pending" &&
        text(approval.title, 256) &&
        text(approval.summary) &&
        optionalText(approval.tool_name) &&
        optionalText(approval.command) &&
        optionalText(approval.cwd) &&
        optionalText(approval.path) &&
        optionalText(approval.diff_preview) &&
        typeof approval.can_switch_mode === "boolean" &&
        (approval.can_approve_for_session === undefined ||
          typeof approval.can_approve_for_session === "boolean") &&
        (event.ordinal === undefined || ordinal(event.ordinal))
      );
    }
    case "approval_resolved":
      return text(event.approval_id, 128) && text(event.status, 32);
    case "turn_finished":
      return (
        text(event.status, 32) &&
        (event.error == null || text(event.error, 64)) &&
        (event.error_detail == null || text(event.error_detail, 1200))
      );
    case "resync_required":
      return true;
    default:
      return false;
  }
}

export function decodeFrame(value: unknown, target: StreamTarget): StreamFrame | undefined {
  if (
    !record(value) ||
    value.scope !== target.scope ||
    value.id !== target.id ||
    !counter(value.seq) ||
    !text(value.turn_id, 128) ||
    !counter(value.ts_ms) ||
    !record(value.event)
  )
    return;
  let event = value.event;
  if (
    (event.type === "tool_started" ||
      event.type === "tool_updated" ||
      event.type === "tool_finished") &&
    record(event.tool) &&
    event.tool.name === "web_fetch" &&
    typeof event.tool.path === "string"
  ) {
    // The Host puts the requested URL in path. A hostname is enough for the
    // chat label, and keeps query parameters and credentials out of that label.
    let path: string | null = null;
    try {
      const url = new URL(event.tool.path);
      if (url.protocol === "https:" || url.protocol === "http:") path = url.hostname;
    } catch {
      // An invalid URL can still have a useful failure receipt.
    }
    event = { ...event, tool: { ...event.tool, path } };
  }
  if (eventMatches(event, target, value.turn_id))
    return (event === value.event ? value : { ...value, event }) as StreamFrame;
}
