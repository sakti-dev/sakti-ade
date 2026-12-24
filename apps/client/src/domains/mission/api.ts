import type { PermissionMode } from "~/contracts/permission-mode";
import { hostOrigin } from "~/shared/host/host-connection";
import {
  bytes,
  conflict,
  input,
  list,
  mission,
  proposal,
  record,
  sameBases,
  sameBrief,
  sameSelection,
  selection,
  u32,
  uuid,
  type AgentSelection,
  type Conflict,
  type Mission,
  type Proposal,
  type ProposalInput,
} from "./wire";
export type { AgentConfiguration, AgentSelection } from "./wire";

const proposals = "/v1/mission-proposals",
  missions = "/v1/missions";
const statusCodes: Record<number, string[]> = {
  400: ["invalid_request"],
  404: ["proposal_not_found", "mission_not_found", "origin_turn_not_found"],
  409: ["request_id_conflict", "leader_attempt_conflict", "revision_exhausted"],
  413: ["request_too_large"],
  422: [
    "unknown_project",
    "project_unavailable",
    "base_unavailable",
    "exploration_unavailable",
    "explore_report_unavailable",
    "origin_turn_not_completed",
    "unknown_agent",
    "agent_unavailable",
    "unsupported_configuration",
    "profile_mismatch",
    "selection_required",
  ],
  503: ["store_unavailable"],
};
export class ServiceError extends Error {
  readonly code: string;
  readonly detail?: Conflict;
  constructor(code: string, detail?: Conflict) {
    super(code);
    this.code = code;
    this.detail = detail;
  }
}
export const invalid = () => new Error("Invalid Mission response");
function requireId(s: string) {
  if (!uuid(s)) throw new ServiceError("invalid_request");
  return s;
}
export async function request(
  path: string,
  signal: AbortSignal,
  success: number[],
  method = "GET",
  value?: unknown,
  conflictFor?: { proposal_id: string; origin_request_id: string },
): Promise<unknown> {
  const body = value === undefined ? undefined : JSON.stringify(value);
  if (body !== undefined && bytes(body) > 65536) throw new ServiceError("request_too_large");
  const r = await fetch(hostOrigin + path, {
    method,
    signal: AbortSignal.any([signal, AbortSignal.timeout(5000)]),
    cache: "no-store",
    redirect: "error",
    ...(body === undefined ? {} : { body, headers: { "Content-Type": "application/json" } }),
  });
  const x: unknown = await r.json();
  if (success.includes(r.status)) return x;
  if (
    r.status === 409 &&
    conflictFor &&
    conflict(x) &&
    x.proposal.proposal_id === conflictFor.proposal_id &&
    x.proposal.origin_request_id === conflictFor.origin_request_id
  )
    throw new ServiceError(x.code, x);
  if (record(x) && typeof x.code === "string" && statusCodes[r.status]?.includes(x.code))
    throw new ServiceError(x.code);
  throw invalid();
}
function params(limit: number, after?: string) {
  if (!Number.isInteger(limit) || limit < 1 || limit > 100 || (after !== undefined && !after))
    throw new ServiceError("invalid_request");
  return "limit=" + limit + (after === undefined ? "" : "&after=" + encodeURIComponent(after));
}
const cursor = (x: unknown): x is string | null =>
  x === null || (typeof x === "string" && x.length > 0);
function unique(ids: string[]) {
  return new Set(ids).size === ids.length;
}
export async function listProposals(
  origin: string | undefined,
  signal: AbortSignal,
  after?: string,
  limit = 50,
) {
  const x = await request(
    proposals +
      "?" +
      (origin === undefined ? "" : "origin_request_id=" + requireId(origin) + "&") +
      params(limit, after),
    signal,
    [200],
  );
  if (
    !record(x) ||
    !list(x.proposals, limit, proposal) ||
    !cursor(x.next_cursor) ||
    x.next_cursor === after ||
    !unique(x.proposals.map((p) => p.proposal_id)) ||
    (origin !== undefined && x.proposals.some((p) => p.origin_request_id !== origin)) ||
    (x.next_cursor !== null && !x.proposals.length)
  )
    throw invalid();
  return { rows: x.proposals, next: x.next_cursor };
}
export async function listMissions(signal: AbortSignal, after?: string, limit = 50) {
  const x = await request(missions + "?" + params(limit, after), signal, [200]);
  if (
    !record(x) ||
    !list(x.missions, limit, isMissionDetail) ||
    !cursor(x.next_cursor) ||
    x.next_cursor === after ||
    !unique(x.missions.map((m) => m.mission_id)) ||
    (x.next_cursor !== null && !x.missions.length)
  )
    throw invalid();
  return { rows: x.missions, next: x.next_cursor };
}
export async function getProposal(id: string, signal: AbortSignal) {
  const x = await request(proposals + "/" + requireId(id), signal, [200]);
  if (!proposal(x) || x.proposal_id !== id) throw invalid();
  return x;
}
export async function getMission(id: string, signal: AbortSignal) {
  const x = await getMissionDetail(id, signal);
  if (!mission(x)) throw invalid();
  return x;
}
export type OnboardingMission = {
  mission_id: string;
  workflow: "onboarding";
  phase: "onboarding" | "done";
  title: string;
  project: { project_id: string; name: string };
};

function isOnboardingMission(x: unknown): x is OnboardingMission {
  return (
    record(x) &&
    uuid(x.mission_id) &&
    x.workflow === "onboarding" &&
    (x.phase === "onboarding" || x.phase === "done") &&
    typeof x.title === "string" &&
    record(x.project) &&
    uuid(x.project.project_id) &&
    typeof x.project.name === "string"
  );
}

export async function getMissionDetail(id: string, signal: AbortSignal) {
  const x = await request(missions + "/" + requireId(id), signal, [200]);
  if (!isMissionDetail(x) || x.mission_id !== id) throw invalid();
  return x;
}
function isMissionDetail(x: unknown): x is Mission | OnboardingMission {
  return mission(x) || isOnboardingMission(x);
}
export async function createProposal(
  origin: string,
  draft: ProposalInput,
  requestId: string,
  signal: AbortSignal,
) {
  if (!input(draft)) throw new ServiceError("invalid_request");
  const x = await request(proposals, signal, [200, 201], "POST", {
    origin_request_id: requireId(origin),
    input: draft,
    request_id: requireId(requestId),
  });
  if (!proposal(x) || x.origin_request_id !== origin) throw invalid();
  return x;
}
export async function reviseProposal(
  p: Proposal,
  draft: ProposalInput,
  requestId: string,
  signal: AbortSignal,
) {
  if (!input(draft) || !u32(p.revision) || p.revision === 0)
    throw new ServiceError("invalid_request");
  const x = await request(
    proposals + "/" + requireId(p.proposal_id),
    signal,
    [200],
    "PUT",
    { request_id: requireId(requestId), expected_revision: p.revision, input: draft },
    p,
  );
  // Replay returns the current proposal, which may already have advanced further.
  if (
    !proposal(x) ||
    x.proposal_id !== p.proposal_id ||
    x.origin_request_id !== p.origin_request_id ||
    x.revision <= p.revision
  )
    throw invalid();
  return x;
}
export async function approveProposal(
  p: Proposal,
  chosen: AgentSelection,
  signal: AbortSignal,
  permissionMode?: PermissionMode,
) {
  if (!selection(chosen) || !u32(p.revision) || !p.revision)
    throw new ServiceError("invalid_request");
  const x = await request(
    proposals + "/" + requireId(p.proposal_id) + "/approval",
    signal,
    [200, 201],
    "POST",
    { revision: p.revision, leader_selection: chosen, permission_mode: permissionMode },
    p,
  );
  if (!record(x) || !proposal(x.proposal) || !mission(x.mission)) throw invalid();
  const a = x.proposal,
    m = x.mission;
  if (
    a.proposal_id !== p.proposal_id ||
    a.origin_request_id !== p.origin_request_id ||
    a.status !== "approved" ||
    a.revision !== p.revision ||
    a.mission_id !== m.mission_id ||
    m.proposal_id !== p.proposal_id ||
    m.proposal_revision !== p.revision ||
    !sameSelection(a.leader_selection, p.leader_selection) ||
    !sameSelection(m.leader_selection, chosen) ||
    !sameBrief(a.brief, p.brief) ||
    !sameBrief(m.brief, p.brief) ||
    !sameBases(a.projects, p.projects) ||
    !sameBases(m.projects, p.projects)
  )
    throw invalid();
  return { proposal: a, mission: m };
}
export async function retryLeader(m: Mission, id: string, signal: AbortSignal) {
  const x = await request(
    missions + "/" + requireId(m.mission_id) + "/leader-retries",
    signal,
    [200, 202],
    "POST",
    { request_id: requireId(id), expected_attempt_id: requireId(m.leader_attempt.attempt_id) },
  );
  if (
    !mission(x) ||
    !sameMission(m, x) ||
    x.leader_attempt.attempt_id === m.leader_attempt.attempt_id
  )
    throw invalid();
  return x;
}
export function sameMission(a: Mission, b: Mission) {
  return (
    a.mission_id === b.mission_id &&
    a.conversation_id === b.conversation_id &&
    a.proposal_id === b.proposal_id &&
    a.proposal_revision === b.proposal_revision &&
    sameBrief(a.brief, b.brief) &&
    sameBases(a.projects, b.projects) &&
    sameSelection(a.leader_selection, b.leader_selection)
  );
}
