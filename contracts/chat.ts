// Phase 0 contract for the shared chat projection. No routes are mounted yet.

export type ChatTarget =
  | { kind: "captain" }
  | { kind: "mission"; mission_id: string }
  | { kind: "worker"; mission_id: string; slice_id: string; attempt_id: string };

export type ChatStatus =
  | "queued"
  | "running"
  | "completed"
  | "failed"
  | "interrupted"
  | "cancelled";
export type ChatRole = "user" | "captain" | "leader" | "worker" | "verifier" | "system";

export type ChatReference =
  | { kind: "proposal"; proposal_id: string; revision: number }
  | { kind: "specification"; mission_id: string; revision: number }
  | { kind: "diff"; mission_id: string; build_id: string }
  | { kind: "file"; project_id: string; revision: string; path: string }
  | { kind: "exploration"; exploration_id: string };

export interface ChatTurn {
  id: string;
  order: number;
  role: ChatRole;
  request_id: string | null;
  status: ChatStatus;
  user_text: string | null;
  started_at: string | null;
  ended_at: string | null;
  error_code: string | null;
}

export type ChatJson = null | boolean | number | string | ChatJson[] | { [key: string]: ChatJson };

type TextPart = {
  kind: "reply" | "thinking" | "agent_update";
  markdown: string;
  streaming: boolean;
};

type ToolPart = {
  kind: "tool";
  tool: string;
  title: string;
  category:
    | "ask"
    | "command"
    | "read"
    | "write"
    | "edit"
    | "find"
    | "search"
    | "web"
    | "exploration"
    | "other";
  status: "running" | "completed" | "failed" | "interrupted";
  input?: ChatJson;
  result?: ChatJson;
  details_truncated: boolean;
  files?: { change: "added" | "modified"; reference: Extract<ChatReference, { kind: "file" }> }[];
};

type TransitionPart = {
  kind: "transition";
  stage:
    | "plan_to_specify"
    | "specify_to_build"
    | "build_to_verify"
    | "verify_to_review"
    | "review_to_done";
  state: "pending" | "applying" | "applied" | "stale" | "denied" | "failed" | "partial";
  title: string;
  detail: string;
  references: ChatReference[];
};

type RequestPart = {
  kind: "permission" | "question";
  title: string;
  detail: string;
  state: "pending" | "answered" | "denied" | "expired" | "cancelled";
};

export type ChatAction =
  | { kind: "approve_proposal"; label: string; proposal_id: string; expected_revision: number }
  | { kind: "approve_specification"; label: string; mission_id: string; expected_revision: number }
  | { kind: "open_build_review"; label: string; mission_id: string; expected_revision: number }
  | { kind: "open_merge_review"; label: string; mission_id: string; lifecycle_version: number }
  | { kind: "open_merge_repair"; label: string; mission_id: string; lifecycle_version: number }
  | {
      kind: "respond_permission";
      label: string;
      attempt_id: string;
      permission_id: string;
      option_id: string;
    }
  | { kind: "answer_question"; label: string; question_id: string; option_id: string };

export type ChatPart = {
  id: string;
  turn_id: string | null;
  order: number;
  parent_id: string | null;
  actions: ChatAction[];
  started_at: string | null;
  ended_at: string | null;
} & (
  | TextPart
  | ToolPart
  | TransitionPart
  | RequestPart
  | { kind: "exploration"; title: string; status: ChatStatus; exploration_id: string }
  | { kind: "notice"; title: string; detail: string; tone: "info" | "warning" | "error" }
  | { kind: "unsupported" }
);

export interface ChatCapabilities {
  send: boolean;
  cancel: boolean;
  finish: boolean;
  activity: boolean;
  displayable_thinking: boolean;
  permission_responses: boolean;
  question_responses: boolean;
}

export interface ChatSnapshot {
  version: 1;
  kind: "snapshot";
  target: ChatTarget;
  conversation_id: string;
  cursor: string;
  before: string | null;
  capabilities: ChatCapabilities;
  turns: ChatTurn[];
  parts: ChatPart[];
}

export type ChatUpdate =
  | { seq: number; kind: "turn_upsert"; turn: ChatTurn }
  | { seq: number; kind: "part_upsert"; part: ChatPart }
  | { seq: number; kind: "capabilities"; capabilities: ChatCapabilities };

export interface ChatChanges {
  version: 1;
  kind: "changes";
  target: ChatTarget;
  conversation_id: string;
  cursor: string;
  has_more: boolean;
  updates: ChatUpdate[];
}

export type ChatReadError = {
  code: "invalid_request" | "conversation_not_found" | "cursor_expired" | "store_unavailable";
};
export interface SubagentRun {
  id: string;
  preset?: string;
  provider?: string;
  model?: string;
  title: string;
  task: string;
  reply: string;
  status: "running" | "completed" | "failed" | "interrupted";
  started_ms?: number;
  ended_ms?: number | null;
}

export type ExploreRun = SubagentRun;

export interface ChatToolActivity {
  ordinal: number;
  kind: "read" | "edit" | "write" | "search" | "command" | "other";
  name?: string;
  path: string | null;
  status: "running" | "pending_approval" | "completed" | "failed" | "interrupted";
  explore_run?: ExploreRun;
  parent_script_id?: string;
  project?: string;
  target_summary?: string;
  detail_preview?: string;
  duration_ms?: number;
}

export interface ChatActivity {
  started_ms: number;
  ended_ms: number | null;
  calls: ChatToolActivity[];
  truncated: boolean;
  /** A provider-approved explanation for display, when available. */
  thinking?: string;
}
