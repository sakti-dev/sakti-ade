import { isPermissionMode, type PermissionMode } from "~/contracts/permission-mode";
import type { AgentSelection } from "~/contracts/agent-selection";
export type { AgentConfiguration, AgentSelection } from "~/contracts/agent-selection";

export interface Brief {
  title: string;
  objective: string;
  constraints: string[];
  acceptance_criteria: string[];
  exploration_ids: string[];
  explore_worker_ids?: string[];
}
export interface ProjectRef {
  project_id: string;
  base_branch: string;
}
export interface ProjectBase extends ProjectRef {
  name: string;
  base_commit: string;
}
export interface ProposalInput {
  brief: Brief;
  projects: ProjectRef[];
  leader_selection: AgentSelection | null;
}
export interface Proposal extends ProposalInput {
  proposal_id: string;
  origin_request_id: string;
  revision: number;
  status: "draft" | "approved";
  projects: ProjectBase[];
  mission_id: string | null;
}
export interface Attempt {
  attempt_id: string;
  status: "queued" | "running" | "completed" | "failed" | "interrupted";
  assistant_text: string;
  error_code: string | null;
}
export interface Mission {
  mission_id: string;
  conversation_id: string;
  proposal_id: string;
  proposal_revision: number;
  phase: "specify" | "build" | "verify" | "in_review" | "done";
  brief: Brief;
  projects: ProjectBase[];
  leader_selection: AgentSelection;
  leader_attempt: Attempt;
  permission_mode?: PermissionMode;
}
export interface Conflict {
  code: "stale_revision" | "base_changed" | "proposal_approved";
  proposal: Proposal;
  changed_projects: {
    project_id: string;
    expected_commit: string;
    current_commit: string | null;
  }[];
}
export const record = (x: unknown): x is Record<string, unknown> =>
  typeof x === "object" && x !== null && !Array.isArray(x);
export const uuid = (x: unknown): x is string =>
  typeof x === "string" &&
  /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(x) &&
  x.length === 36;
export const u32 = (x: unknown): x is number =>
  typeof x === "number" && Number.isInteger(x) && x >= 0 && x <= 0xffffffff;
const positive = (x: unknown): x is number => u32(x) && x !== 0;
export const bytes = (s: string) => new TextEncoder().encode(s).length;
export const bounded = (x: unknown, max: number): x is string =>
  typeof x === "string" && x.length <= max && bytes(x) <= max;
export const nonblank = (x: unknown, max: number): x is string => bounded(x, max) && !!x.trim();
export const agentId = (x: unknown): x is string =>
  typeof x === "string" && /^[a-z][a-z0-9-]{0,63}$/.test(x) && !/\s/.test(x);
const distinct = (xs: readonly string[]) => new Set(xs).size === xs.length;
export function list<T>(x: unknown, max: number, check: (v: unknown) => v is T, min = 0): x is T[] {
  return Array.isArray(x) && x.length >= min && x.length <= max && x.every(check);
}
export function selection(x: unknown): x is AgentSelection {
  if (!record(x) || !record(x.configuration) || !(x.profile_id === null || uuid(x.profile_id)))
    return false;
  const c = x.configuration;
  return (
    agentId(c.agent_id) &&
    (c.model === null || nonblank(c.model, 256)) &&
    record(c.options) &&
    Object.keys(c.options).length <= 32 &&
    Object.entries(c.options).every(([k, v]) => k.length > 0 && bounded(k, 64) && bounded(v, 256))
  );
}
export function sameSelection(a: AgentSelection | null, b: AgentSelection | null) {
  if (!a || !b) return a === b;
  const x = a.configuration,
    y = b.configuration;
  return (
    a.profile_id === b.profile_id &&
    x.agent_id === y.agent_id &&
    x.model === y.model &&
    Object.keys(x.options).length === Object.keys(y.options).length &&
    Object.entries(x.options).every(
      ([k, v]) => Object.prototype.hasOwnProperty.call(y.options, k) && y.options[k] === v,
    )
  );
}
export function isBrief(x: unknown): x is Brief {
  const line = (v: unknown): v is string => nonblank(v, 2048);
  return (
    record(x) &&
    nonblank(x.title, 128) &&
    // oxlint-disable-next-line eslint/no-control-regex -- Mission titles reject control characters.
    !/[\u0000-\u001f\u007f-\u009f]/.test(x.title) &&
    nonblank(x.objective, 8192) &&
    list(x.constraints, 32, line) &&
    list(x.acceptance_criteria, 32, line, 1) &&
    list(x.exploration_ids, 32, uuid) &&
    distinct(x.exploration_ids) &&
    (x.explore_worker_ids === undefined ||
      (list(x.explore_worker_ids, 8, uuid) && distinct(x.explore_worker_ids))) &&
    bytes(JSON.stringify(x)) <= 32768
  );
}
function branch(x: unknown): x is string {
  if (
    typeof x !== "string" ||
    !x.startsWith("refs/heads/") ||
    x.endsWith(".") ||
    // oxlint-disable-next-line eslint/no-control-regex -- Git ref names reject control characters.
    /[\x00-\x20\x7f~^:?*[\\]/.test(x) ||
    x.includes("..") ||
    x.includes("@{")
  )
    return false;
  return x
    .split("/")
    .every((part) => part.length > 0 && !part.startsWith(".") && !part.endsWith(".lock"));
}
const commit = (x: unknown): x is string =>
  typeof x === "string" && (x.length === 40 || x.length === 64) && !/[^0-9a-f]/.test(x);
const ref = (x: unknown): x is ProjectRef =>
  record(x) && uuid(x.project_id) && branch(x.base_branch);
const base = (x: unknown): x is ProjectBase =>
  record(x) && typeof x.name === "string" && !!x.name.trim() && commit(x.base_commit) && ref(x);
function projects<T extends ProjectRef>(x: unknown, check: (v: unknown) => v is T): x is T[] {
  return list(x, 8, check, 1) && distinct(x.map((p) => p.project_id));
}
export function input(x: unknown): x is ProposalInput {
  return (
    record(x) &&
    isBrief(x.brief) &&
    projects(x.projects, ref) &&
    (x.leader_selection === null || selection(x.leader_selection))
  );
}
export function proposal(x: unknown): x is Proposal {
  return (
    record(x) &&
    uuid(x.proposal_id) &&
    uuid(x.origin_request_id) &&
    positive(x.revision) &&
    ((x.status === "draft" && x.mission_id === null) ||
      (x.status === "approved" && uuid(x.mission_id))) &&
    projects(x.projects, base) &&
    input(x)
  );
}
const failures = [
  "harness_unavailable",
  "index_unavailable",
  "harness_auth_required",
  "harness_failed",
  "harness_timeout",
  "reply_too_large",
  "project_unavailable",
];
function attempt(x: unknown): x is Attempt {
  if (!record(x) || !uuid(x.attempt_id) || typeof x.assistant_text !== "string") return false;
  if (x.status === "failed")
    return typeof x.error_code === "string" && failures.includes(x.error_code);
  if (x.status === "interrupted") return x.error_code === "host_interrupted";
  return (
    (x.status === "queued" || x.status === "running" || x.status === "completed") &&
    x.error_code === null
  );
}
export const isMissionPhase = (value: unknown): value is Mission["phase"] =>
  value === "specify" ||
  value === "build" ||
  value === "verify" ||
  value === "in_review" ||
  value === "done";

export function mission(x: unknown): x is Mission {
  return (
    record(x) &&
    uuid(x.mission_id) &&
    uuid(x.conversation_id) &&
    uuid(x.proposal_id) &&
    positive(x.proposal_revision) &&
    isMissionPhase(x.phase) &&
    (x.permission_mode === undefined || isPermissionMode(x.permission_mode)) &&
    isBrief(x.brief) &&
    projects(x.projects, base) &&
    selection(x.leader_selection) &&
    attempt(x.leader_attempt)
  );
}
export function conflict(x: unknown): x is Conflict {
  if (!record(x) || !proposal(x.proposal) || !Array.isArray(x.changed_projects)) return false;
  const p = x.proposal;
  if (x.code === "proposal_approved") return p.status === "approved" && !x.changed_projects.length;
  if (x.code === "stale_revision") return !x.changed_projects.length;
  return (
    x.code === "base_changed" &&
    p.status === "draft" &&
    x.changed_projects.length > 0 &&
    x.changed_projects.length <= p.projects.length &&
    x.changed_projects.every(
      (c) =>
        record(c) &&
        uuid(c.project_id) &&
        p.projects.some(
          (b) => b.project_id === c.project_id && b.base_commit === c.expected_commit,
        ) &&
        (c.current_commit === null || commit(c.current_commit)) &&
        c.current_commit !== c.expected_commit,
    ) &&
    distinct(x.changed_projects.map((c) => c.project_id))
  );
}
export function sameBrief(a: Brief, b: Brief) {
  return (
    a.title === b.title &&
    a.objective === b.objective &&
    sameStrings(a.constraints, b.constraints) &&
    sameStrings(a.acceptance_criteria, b.acceptance_criteria) &&
    sameStrings(a.exploration_ids, b.exploration_ids) &&
    sameStrings(a.explore_worker_ids ?? [], b.explore_worker_ids ?? [])
  );
}
function sameStrings(a: string[], b: string[]) {
  return a.length === b.length && a.every((s, i) => s === b[i]);
}
export function sameBases(a: ProjectBase[], b: ProjectBase[]) {
  return (
    a.length === b.length &&
    a.every((x) =>
      b.some(
        (y) =>
          x.project_id === y.project_id &&
          x.base_branch === y.base_branch &&
          x.base_commit === y.base_commit &&
          x.name === y.name,
      ),
    )
  );
}
