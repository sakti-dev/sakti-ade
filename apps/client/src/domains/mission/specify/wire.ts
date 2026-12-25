import type {
  MissionConversation,
  MissionSpecification,
  MissionTurn,
  ProjectSpecification,
  SpecificationContent,
  SpecificationRevision,
} from "~/contracts/specify";
import { isChatActivity } from "~/domains/chat/activity-wire";
import {
  bounded,
  bytes,
  list,
  isMissionPhase,
  nonblank,
  record,
  sameSelection,
  selection,
  u32,
  uuid,
  type Mission,
} from "../wire";

export const KiB = 1024;
export const positive = (x: unknown): x is number => u32(x) && x > 0;
export const active = (t: MissionTurn) => t.status === "running" || t.status === "queued";
export type Scope = {
  mission_id: string;
  conversation_id: string;
  leader_attempt?: { attempt_id: string };
  phase: Mission["phase"];
  projects: { project_id: string; name: string }[];
};
export function isScope(x: unknown, id: string): x is Scope {
  return (
    record(x) &&
    uuid(x.mission_id) &&
    x.mission_id === id &&
    uuid(x.conversation_id) &&
    (x.leader_attempt === undefined ||
      (record(x.leader_attempt) && uuid(x.leader_attempt.attempt_id))) &&
    isMissionPhase(x.phase) &&
    list(
      x.projects,
      8,
      (p): p is Scope["projects"][number] =>
        record(p) && uuid(p.project_id) && typeof p.name === "string" && !!p.name.trim(),
      1,
    ) &&
    new Set(x.projects.map((p) => p.project_id)).size === x.projects.length
  );
}
const failures = [
  "harness_unavailable",
  "index_unavailable",
  "harness_auth_required",
  "harness_failed",
  "harness_timeout",
  "reply_too_large",
  "unsupported_configuration",
  "policy_unsupported",
];
export function isTurn(x: unknown): x is MissionTurn {
  if (
    !record(x) ||
    !uuid(x.turn_id) ||
    !selection(x.selection) ||
    !(x.origin === "approval"
      ? x.request_id === null
      : x.origin === "message" && uuid(x.request_id)) ||
    !nonblank(x.user_text, 8 * KiB) ||
    !bounded(x.assistant_text, 32 * KiB) ||
    (x.activity !== undefined && !isChatActivity(x.activity))
  )
    return false;
  switch (x.status) {
    case "queued":
      return x.error_code === null && !x.assistant_text;
    case "completed":
    case "running":
      return x.error_code === null;
    case "interrupted":
      return x.error_code === "host_interrupted";
    case "cancelled":
      return x.error_code === "user_cancelled";
    case "failed":
      return typeof x.error_code === "string" && failures.includes(x.error_code);
    default:
      return false;
  }
}
// Older Hosts omit the phase capability. Only an unlocked Specify panel
// may use that legacy fallback; the current shared contract requires it.
export type ConversationSnapshot = Omit<MissionConversation, "can_message_leader"> & {
  can_message_leader?: boolean;
};
export function isConversation(x: unknown, scope: Scope): x is ConversationSnapshot {
  if (
    !record(x) ||
    x.mission_id !== scope.mission_id ||
    x.conversation_id !== scope.conversation_id ||
    (x.can_message_leader !== undefined && typeof x.can_message_leader !== "boolean") ||
    !selection(x.default_selection) ||
    !Array.isArray(x.turns) ||
    x.turns.length < 1 ||
    !x.turns.every(isTurn)
  )
    return false;
  const turns = x.turns as MissionTurn[],
    first = turns[0],
    last = turns[turns.length - 1];
  return (
    first.origin === "approval" &&
    first.turn_id === x.conversation_id &&
    turns.slice(1).every((t) => t.origin === "message") &&
    new Set(turns.map((t) => t.turn_id)).size === turns.length &&
    new Set(turns.map((t) => t.request_id)).size === turns.length &&
    turns.filter(active).length <= 1 &&
    turns.slice(1, -1).every((t) => !active(t)) &&
    sameSelection(last.selection, x.default_selection)
  );
}
export function isContent(x: unknown, scope: Scope): x is SpecificationContent {
  return (
    record(x) &&
    nonblank(x.markdown, 48 * KiB) &&
    (x.verification_check === undefined ||
      (record(x.verification_check) &&
        (x.verification_check.source === undefined ||
          x.verification_check.source === "mission_worktree") &&
        nonblank(x.verification_check.script, 256) &&
        x.verification_check.script
          .split("/")
          .every((part) => /^[A-Za-z0-9_-][A-Za-z0-9._-]*$/.test(part)))) &&
    list(
      x.projects,
      8,
      (p): p is ProjectSpecification =>
        record(p) &&
        uuid(p.project_id) &&
        scope.projects.some((m) => m.project_id === p.project_id) &&
        bounded(p.markdown, 16 * KiB),
    ) &&
    x.projects.every((p, i, all) => i === 0 || all[i - 1].project_id < p.project_id) &&
    bytes(
      JSON.stringify({
        markdown: x.markdown,
        projects: x.projects.map((p) => ({ project_id: p.project_id, markdown: p.markdown })),
        verification_check: x.verification_check,
      }),
    ) <=
      64 * KiB
  );
}
export function isRevision(x: unknown, scope: Scope): x is SpecificationRevision {
  return (
    record(x) &&
    x.mission_id === scope.mission_id &&
    positive(x.revision) &&
    (x.origin === "leader"
      ? uuid(x.source_turn_id)
      : x.origin === "user" && x.source_turn_id === null) &&
    isContent(x.content, scope)
  );
}
export function isSpecification(x: unknown, scope: Scope): x is MissionSpecification {
  return (
    record(x) &&
    x.mission_id === scope.mission_id &&
    (x.current === null
      ? x.approved_revision === null
      : isRevision(x.current, scope) &&
        (x.approved_revision === null ||
          (positive(x.approved_revision) && x.approved_revision <= x.current.revision)))
  );
}
export function sameContent(a: SpecificationContent, b: SpecificationContent) {
  return (
    a.markdown === b.markdown &&
    a.verification_check?.script === b.verification_check?.script &&
    a.verification_check?.source === b.verification_check?.source &&
    a.projects.length === b.projects.length &&
    a.projects.every(
      (p, i) => p.project_id === b.projects[i].project_id && p.markdown === b.projects[i].markdown,
    )
  );
}
export function sameRevision(a: SpecificationRevision, b: SpecificationRevision) {
  return (
    a.mission_id === b.mission_id &&
    a.revision === b.revision &&
    a.origin === b.origin &&
    a.source_turn_id === b.source_turn_id &&
    sameContent(a.content, b.content)
  );
}
