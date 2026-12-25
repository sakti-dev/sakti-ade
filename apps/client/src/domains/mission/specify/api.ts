import type {
  ApproveSpecification,
  CancelMissionTurn,
  MissionSpecification,
  SaveSpecification,
  SpecificationRevision,
  SubmitMissionTurn,
} from "~/contracts/specify";
import { hostOrigin } from "~/shared/host/host-connection";
import { bytes, nonblank, record, sameSelection, selection, u32, uuid } from "../wire";
import { readReviewedDocuments, type ReferenceScope } from "./references";
import {
  isContent,
  isConversation,
  isRevision,
  isScope,
  isSpecification,
  isTurn,
  KiB,
  positive,
  sameContent,
  sameRevision,
  type Scope,
} from "./wire";

const errors: Record<number, string[]> = {
  400: ["invalid_request"],
  404: ["mission_not_found", "turn_not_found", "specification_not_found"],
  409: [
    "request_id_conflict",
    "conversation_busy",
    "turn_conflict",
    "leader_messaging_closed",
    "mission_not_in_specify",
    "revision_exhausted",
  ],
  413: ["request_too_large"],
  422: [
    "contract_freeze_check_unavailable",
    "contract_freeze_check_snapshot_missing",
    "unknown_agent",
    "agent_unavailable",
    "unsupported_configuration",
    "profile_mismatch",
    "policy_unsupported",
  ],
  503: ["store_unavailable"],
};
export class SpecifyError extends Error {
  readonly code: string;
  readonly current?: MissionSpecification;
  constructor(code: string, current?: MissionSpecification) {
    super(code);
    this.code = code;
    this.current = current;
  }
}
function check(ok: boolean) {
  if (!ok) throw new SpecifyError("invalid_request");
}
function invalid(): never {
  throw new Error("Invalid Specify response");
}
async function json(
  id: string,
  suffix: string,
  signal: AbortSignal,
  status: number[],
  method = "GET",
  value?: unknown,
  scope?: Scope,
) {
  check(uuid(id));
  const body = value === undefined ? undefined : JSON.stringify(value);
  if (body !== undefined && bytes(body) > (method === "PUT" ? 128 : 64) * KiB)
    throw new SpecifyError("request_too_large");
  const res = await fetch(hostOrigin + "/v1/missions/" + id + suffix, {
    method,
    signal: AbortSignal.any([signal, AbortSignal.timeout(8000)]),
    cache: "no-store",
    redirect: "error",
    ...(body === undefined ? {} : { body, headers: { "Content-Type": "application/json" } }),
  });
  const x: unknown = await res.json();
  if (status.includes(res.status)) return x;
  if (
    res.status === 409 &&
    scope &&
    record(x) &&
    x.code === "specification_conflict" &&
    isSpecification(x.specification, scope)
  )
    throw new SpecifyError(x.code, x.specification);
  if (record(x) && typeof x.code === "string" && errors[res.status]?.includes(x.code))
    throw new SpecifyError(x.code);
  return invalid();
}
export async function scopeFor(id: string, s: AbortSignal) {
  const x = await json(id, "", s, [200]);
  return isScope(x, id) ? x : invalid();
}
export async function conversation(scope: Scope, s: AbortSignal) {
  const x = await json(scope.mission_id, "/conversation", s, [200]);
  return isConversation(x, scope) ? x : invalid();
}
export async function specification(scope: Scope, s: AbortSignal) {
  const x = await json(scope.mission_id, "/specification", s, [200]);
  return isSpecification(x, scope) ? x : invalid();
}
export async function historical(scope: Scope, n: number, s: AbortSignal) {
  check(positive(n));
  const x = await json(scope.mission_id, "/specification/revisions/" + n, s, [200]);
  return isRevision(x, scope) && x.revision === n ? x : invalid();
}
export async function references(scope: ReferenceScope, n: number, s: AbortSignal) {
  check(positive(n));
  const x = await json(scope.mission_id, "/specification/revisions/" + n + "/references", s, [200]);
  return readReviewedDocuments(x, scope) ?? invalid();
}
export async function submit(scope: Scope, p: SubmitMissionTurn, s: AbortSignal) {
  check(
    uuid(p.request_id) &&
      nonblank(p.text, 8 * KiB) &&
      (p.selection === null || selection(p.selection)),
  );
  const x = await json(scope.mission_id, "/turns", s, [200, 202], "POST", p);
  return isTurn(x) &&
    x.origin === "message" &&
    x.turn_id !== scope.conversation_id &&
    x.request_id === p.request_id &&
    x.user_text === p.text &&
    (p.selection === null || sameSelection(p.selection, x.selection))
    ? x
    : invalid();
}
export async function cancel(scope: Scope, p: CancelMissionTurn, s: AbortSignal) {
  check(uuid(p.expected_turn_id) && uuid(p.request_id));
  const x = await json(scope.mission_id, "/turns/cancel", s, [200], "POST", p);
  return isTurn(x) &&
    x.origin === (p.expected_turn_id === scope.conversation_id ? "approval" : "message") &&
    x.status === "cancelled" &&
    x.turn_id === p.expected_turn_id
    ? x
    : invalid();
}
export async function save(scope: Scope, p: SaveSpecification, s: AbortSignal) {
  check(uuid(p.request_id) && u32(p.expected_revision) && isContent(p.content, scope));
  const x = await json(scope.mission_id, "/specification", s, [200, 201], "PUT", p, scope);
  return isRevision(x, scope) &&
    x.origin === "user" &&
    x.revision === p.expected_revision + 1 &&
    sameContent(x.content, p.content)
    ? x
    : invalid();
}
export async function approve(
  scope: Scope,
  p: ApproveSpecification,
  reviewed: SpecificationRevision,
  s: AbortSignal,
) {
  check(uuid(p.request_id) && p.revision === reviewed.revision && isRevision(reviewed, scope));
  const x = await json(scope.mission_id, "/specification/approval", s, [200], "POST", p, scope);
  return isRevision(x, scope) && sameRevision(x, reviewed) ? x : invalid();
}
