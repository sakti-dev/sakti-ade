// Read-only DTOs shared with the Host. Never infer authority from field presence alone.
import type {
  BuildPreparation,
  BuildPreparationError,
  BuildPreview,
  BuildWorktree,
  ProposalProject,
} from "~/contracts/build";
import type {
  MissionSpecification,
  ProjectSpecification,
  SpecificationRevision,
} from "~/contracts/specify";
import { bounded, bytes, list, nonblank, record, u32, uuid } from "../wire";

const positive = (x: unknown): x is number => u32(x) && x > 0;
const unique = (ids: string[]) => new Set(ids).size === ids.length;
const ordered = (ids: string[]) => ids.every((id, i) => !i || ids[i - 1] < id);
function localRef(x: unknown): x is string {
  return (
    nonblank(x, 4096) &&
    x.startsWith("refs/heads/") &&
    !x.endsWith(".") &&
    // oxlint-disable-next-line eslint/no-control-regex -- Git ref names reject control characters.
    !/[\x00-\x20\x7f~^:?*[\\]/.test(x) &&
    !x.includes("..") &&
    !x.includes("@{") &&
    x.split("/").every((part) => !!part && !part.startsWith(".") && !part.endsWith(".lock"))
  );
}
const oid = (x: unknown): x is string =>
  typeof x === "string" && [40, 64].includes(x.length) && !/[^a-f0-9]/.test(x);
const project = (x: unknown): x is ProposalProject =>
  record(x) &&
  uuid(x.project_id) &&
  nonblank(x.name, 4096) &&
  localRef(x.base_branch) &&
  oid(x.base_commit);
const appendix = (x: unknown): x is ProjectSpecification =>
  record(x) && uuid(x.project_id) && bounded(x.markdown, 16 * 1024);
function revision(x: unknown, id: string): x is SpecificationRevision {
  if (
    !record(x) ||
    x.mission_id !== id ||
    !positive(x.revision) ||
    !(x.origin === "leader"
      ? uuid(x.source_turn_id)
      : x.origin === "user" && x.source_turn_id === null)
  )
    return false;
  const c = x.content;
  return (
    record(c) &&
    nonblank(c.markdown, 48 * 1024) &&
    list(c.projects, 8, appendix) &&
    ordered(c.projects.map((p) => p.project_id)) &&
    bytes(JSON.stringify(c)) <= 64 * 1024
  );
}
export function specification(x: unknown, id: string): x is MissionSpecification {
  return (
    uuid(id) &&
    record(x) &&
    x.mission_id === id &&
    (x.current === null
      ? x.approved_revision === null
      : revision(x.current, id) &&
        (x.approved_revision === null ||
          (positive(x.approved_revision) && x.approved_revision <= x.current.revision)))
  );
}
export function preview(x: unknown, id: string): x is BuildPreview {
  if (
    !uuid(id) ||
    !record(x) ||
    x.mission_id !== id ||
    !revision(x.specification, id) ||
    !list(x.projects, 8, project, 1)
  )
    return false;
  const ids = x.projects.map((p) => p.project_id);
  return unique(ids) && x.specification.content.projects.every((p) => ids.includes(p.project_id));
}
const errors: readonly BuildPreparationError[] = [
  "project_unavailable",
  "base_changed",
  "branch_taken",
  "path_taken",
  "git_failed",
  "projection_failed",
  "host_interrupted",
  "worktree_changed",
];
const failure = (x: unknown) => errors.some((code) => x === code);
function member(x: unknown, id: string): x is BuildWorktree {
  if (
    !record(x) ||
    !uuid(x.project_id) ||
    !localRef(x.base_branch) ||
    !oid(x.base_commit) ||
    x.branch !== "sakti/m/" + id + "/" + x.project_id
  )
    return false;
  if (
    x.path !== null &&
    !(
      nonblank(x.path, 4096) &&
      x.path.startsWith("/") &&
      !x.path.includes("\0") &&
      x.path
        .split("/")
        .slice(1)
        .every((s) => !!s && s !== "." && s !== "..") &&
      x.path.endsWith("/missions/" + id + "/worktrees/" + x.project_id)
    )
  )
    return false;
  switch (x.status) {
    case "pending":
    case "creating":
      return x.error_code === null;
    case "ready":
      return x.path !== null && x.error_code === null;
    case "failed":
    case "needs_attention":
      return failure(x.error_code);
    default:
      return false;
  }
}
export function preparation(x: unknown, id: string): x is BuildPreparation {
  if (
    !uuid(id) ||
    !record(x) ||
    x.mission_id !== id ||
    !uuid(x.build_id) ||
    !positive(x.specification_revision) ||
    !list(x.projects, 8, (p): p is BuildWorktree => member(p, id), 1) ||
    !unique(x.projects.map((p) => p.project_id))
  )
    return false;
  switch (x.status) {
    case "ready":
      return x.error_code === null && x.projects.every((p) => p.status === "ready");
    case "preparing":
      return x.error_code === null;
    case "interrupted":
      return x.error_code === "host_interrupted";
    case "failed":
      return (
        failure(x.error_code) &&
        x.projects.some((p) => p.status === "failed" || p.status === "needs_attention")
      );
    default:
      return false;
  }
}
// A retry or reload may change progress, but cannot rewrite an existing authorization.
type Pin = Pick<ProposalProject, "project_id" | "base_branch" | "base_commit">;
function samePins(a: Pin[], b: Pin[]) {
  return (
    a.length === b.length &&
    a.every((p) =>
      b.some(
        (q) =>
          q.project_id === p.project_id &&
          q.base_branch === p.base_branch &&
          q.base_commit === p.base_commit,
      ),
    )
  );
}
export function matchesReview(p: BuildPreview, b: BuildPreparation) {
  return (
    p.mission_id === b.mission_id &&
    p.specification.revision === b.specification_revision &&
    samePins(p.projects, b.projects)
  );
}
export function sameBuild(a: BuildPreparation, b: BuildPreparation) {
  return (
    a.build_id === b.build_id &&
    a.mission_id === b.mission_id &&
    a.specification_revision === b.specification_revision &&
    samePins(a.projects, b.projects)
  );
}
// A refresh may reveal a newer specification, never a rewritten immutable version.
export function consistentReview(a: BuildPreview, b: BuildPreview) {
  const before = a.specification,
    after = b.specification;
  if (after.revision < before.revision) return false;
  if (
    after.revision === before.revision &&
    (before.origin !== after.origin ||
      before.source_turn_id !== after.source_turn_id ||
      before.content.markdown !== after.content.markdown ||
      before.content.projects.length !== after.content.projects.length ||
      before.content.projects.some(
        (p, i) =>
          p.project_id !== after.content.projects[i].project_id ||
          p.markdown !== after.content.projects[i].markdown,
      ))
  )
    return false;
  return (
    a.mission_id === b.mission_id &&
    a.projects.length === b.projects.length &&
    a.projects.every((x) =>
      b.projects.some((y) => y.project_id === x.project_id && y.base_branch === x.base_branch),
    )
  );
}
