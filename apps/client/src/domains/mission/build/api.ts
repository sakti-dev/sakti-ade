import type {
  ApproveBuild,
  BuildPreparation,
  BuildPreview,
  RetryBuildPreparation,
} from "~/contracts/build";
import type { MissionSpecification } from "~/contracts/specify";
import { hostOrigin } from "~/shared/host/host-connection";
import { bytes, record, uuid } from "../wire";
import {
  matchesReview,
  preparation,
  preview,
  sameBuild,
  consistentReview,
  specification,
} from "./wire";

const codes: Record<number, string[]> = {
  400: ["invalid_request"],
  404: ["mission_not_found", "build_not_found"],
  409: [
    "request_id_conflict",
    "build_in_progress",
    "build_approval_conflict",
    "worktree_conflict",
    "revision_exhausted",
  ],
  413: ["request_too_large"],
  422: ["specification_not_approved", "project_unavailable", "base_unavailable"],
  503: ["store_unavailable"],
};
export class BuildIssue extends Error {
  readonly code: string;
  readonly review?: BuildPreview;
  readonly specification?: MissionSpecification;
  constructor(code: string, review?: BuildPreview, spec?: MissionSpecification) {
    super(code);
    this.code = code;
    this.review = review;
    this.specification = spec;
  }
}
const invalid = () => new Error("Invalid Build response");
async function request(
  id: string,
  route: "build" | "build-preview" | "build/retry",
  signal: AbortSignal,
  op?: ApproveBuild | RetryBuildPreparation,
  reviewed?: BuildPreview,
): Promise<unknown> {
  if (!uuid(id) || (op && !uuid(op.request_id))) throw new BuildIssue("invalid_request");
  const body = op && JSON.stringify(op);
  if (body && bytes(body) > 65536) throw new BuildIssue("request_too_large");
  const r = await fetch(hostOrigin + "/v1/missions/" + id + "/" + route, {
    method: body ? "POST" : "GET",
    redirect: "error",
    cache: "no-store",
    signal: AbortSignal.any([signal, AbortSignal.timeout(5000)]),
    ...(body ? { body, headers: { "Content-Type": "application/json" } } : {}),
  });
  const raw = await r.text();
  if (raw.length > 512 * 1024 || bytes(raw) > 512 * 1024) throw invalid();
  const x: unknown = JSON.parse(raw);
  if (r.status === 200 || (op && r.status === 202)) return x;
  if (!record(x) || typeof x.code !== "string") throw invalid();
  if (
    r.status === 409 &&
    (x.code === "base_changed" || (x.code === "build_approval_conflict" && "preview" in x))
  ) {
    if (!reviewed || !preview(x.preview, id) || !consistentReview(reviewed, x.preview))
      throw invalid();
    throw new BuildIssue(x.code, x.preview);
  }
  if (
    r.status === 409 &&
    (x.code === "specification_conflict" || x.code === "specification_not_approved")
  ) {
    if (!specification(x.specification, id)) throw invalid();
    throw new BuildIssue(x.code, undefined, x.specification);
  }
  if (codes[r.status]?.includes(x.code)) throw new BuildIssue(x.code);
  throw invalid();
}
export async function getBuild(id: string, signal: AbortSignal): Promise<BuildPreparation | null> {
  try {
    const x = await request(id, "build", signal);
    if (!preparation(x, id)) throw invalid();
    return x;
  } catch (e) {
    if (e instanceof BuildIssue && e.code === "build_not_found") return null;
    throw e;
  }
}
export async function getPreview(id: string, signal: AbortSignal): Promise<BuildPreview> {
  const x = await request(id, "build-preview", signal);
  if (!preview(x, id)) throw invalid();
  return x;
}
export async function approveBuild(
  p: BuildPreview,
  requestId: string,
  signal: AbortSignal,
): Promise<BuildPreparation> {
  if (!preview(p, p.mission_id)) throw new BuildIssue("invalid_request");
  const projects = [...p.projects]
    .sort((a, b) => (a.project_id < b.project_id ? -1 : a.project_id > b.project_id ? 1 : 0))
    .map(({ project_id, name, base_branch, base_commit }) => ({
      project_id,
      name,
      base_branch,
      base_commit,
    }));
  const x = await request(
    p.mission_id,
    "build",
    signal,
    { request_id: requestId, specification_revision: p.specification.revision, projects },
    p,
  );
  if (!preparation(x, p.mission_id) || !matchesReview(p, x)) throw invalid();
  return x;
}
export async function retryBuild(
  b: BuildPreparation,
  requestId: string,
  signal: AbortSignal,
): Promise<BuildPreparation> {
  if (!preparation(b, b.mission_id) || (b.status !== "failed" && b.status !== "interrupted"))
    throw new BuildIssue("invalid_request");
  const x = await request(b.mission_id, "build/retry", signal, {
    request_id: requestId,
    expected_build_id: b.build_id,
  });
  if (
    !preparation(x, b.mission_id) ||
    !sameBuild(b, x) ||
    b.projects.some(
      (previous) =>
        previous.status === "ready" &&
        !x.projects.some(
          (p) =>
            p.project_id === previous.project_id &&
            (p.status === "ready" || p.status === "needs_attention"),
        ),
    )
  )
    throw invalid();
  return x;
}
