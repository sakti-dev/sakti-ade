/** Shared structural wire shapes; API decoders must also validate semantic invariants. */
import type { SpecificationRevision } from "./specify";
export interface ProposalProject { project_id:string;name:string;base_branch:string;base_commit:string }
export type BuildPreparationStatus = "preparing" | "ready" | "failed" | "interrupted";
export type WorktreePreparationStatus = "pending" | "creating" | "ready" | "failed" | "needs_attention";
export type BuildPreparationError = "project_unavailable" | "base_changed" | "branch_taken" | "path_taken" | "git_failed" | "projection_failed" | "host_interrupted" | "worktree_changed";
export type BuildConflictCode = "base_changed" | "build_approval_conflict";
export interface BuildPreview {
  mission_id: string;
  specification: SpecificationRevision;
  projects: (ProposalProject)[];
}
export interface ApproveBuild {
  request_id: string;
  specification_revision: number;
  projects: (ProposalProject)[];
}
export interface BuildWorktree {
  project_id: string;
  base_branch: string;
  base_commit: string;
  branch: string;
  path: string | null;
  status: WorktreePreparationStatus;
  error_code: BuildPreparationError | null;
}
export interface BuildPreparation {
  build_id: string;
  mission_id: string;
  specification_revision: number;
  status: BuildPreparationStatus;
  projects: (BuildWorktree)[];
  error_code: BuildPreparationError | null;
}
export interface RetryBuildPreparation {
  request_id: string;
  expected_build_id: string;
}
export interface BuildConflict {
  code: BuildConflictCode;
  preview: BuildPreview;
}
