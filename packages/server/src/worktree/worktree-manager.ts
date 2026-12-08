import fs from "node:fs";
import path from "node:path";

import { pruneCodedbIndex } from "../codedb/codedb-index.ts";
import {
  branchExists,
  hasCleanWorktree,
  isGitRepository,
  isGitRepositoryWithHead,
  listUnmergedPaths,
  resolveCurrentBranch,
  runGit,
} from "./git.ts";

/**
 * Managed git worktrees for Missions: one branch `sakti/<slug>` and one
 * directory `<worktreesRoot>/<projectId>/<slug>` per Mission, with the
 * project's dependency caches symlinked in so each worktree is usable
 * without reinstalling.
 */

/**
 * Top-level, gitignored dependency caches worth symlinking instead of
 * copying. Ordered so the common ecosystems hit first.
 */
export const DEPENDENCY_DIR_LINKS = [
  "node_modules",
  ".venv",
  "venv",
  "target",
  ".turbo",
  ".next",
  ".parcel-cache",
  ".gradle",
  "vendor/bundle",
] as const;

export type WorktreeFailureReason = "not_git_repo" | "no_head" | "branch_taken" | "git_failed";

export interface CreateMissionWorktreeInput {
  readonly projectRootPath: string;
  readonly worktreesRoot: string;
  readonly projectId: string;
  readonly missionName: string;
  /** Branches already owned by this project's other Missions. */
  readonly takenBranches?: readonly string[];
  readonly takenSlugs?: readonly string[];
  /** Overrides the detected base branch (`main`, `master`, …). */
  readonly baseBranch?: string | null | undefined;
}

export type CreateMissionWorktreeResult =
  | {
      readonly ok: true;
      readonly branch: string;
      readonly slug: string;
      readonly worktreePath: string;
      readonly baseBranch: string;
      readonly linkedDependencyDirs: readonly string[];
    }
  | {
      readonly ok: false;
      readonly reason: WorktreeFailureReason;
      readonly message: string;
    };

export type MergeMissionResult =
  | { readonly ok: true; readonly branch: string }
  | {
      readonly ok: false;
      readonly reason: "dirty_root" | "merge_conflict" | "git_failed";
      readonly message: string;
      readonly conflicts: readonly string[];
    };

export interface ArchiveMissionWorktreeResult {
  readonly ok: boolean;
  readonly message?: string;
}

const MAX_SLUG_ATTEMPTS = 50;

/** Filesystem/git-safe slug, e.g. "Simplify Session Store" → "simplify-session-store". */
export const missionSlug = (name: string): string => {
  const slug = name
    .toLowerCase()
    .replaceAll(/[^a-z0-9]+/gu, "-")
    .replaceAll(/^-+|-+$/gu, "")
    .slice(0, 48);
  return slug.length > 0 ? slug : "mission";
};

/** The base branch a Mission worktree branches from and merges back into. */
export const resolveBaseBranch = (
  projectRootPath: string,
  fallback?: string | null | undefined,
): string => {
  if (fallback !== null && fallback !== undefined && fallback.length > 0) {
    return fallback;
  }
  const current = resolveCurrentBranch(projectRootPath);
  if (current !== null) {
    return current;
  }
  if (branchExists(projectRootPath, "main")) {
    return "main";
  }
  if (branchExists(projectRootPath, "master")) {
    return "master";
  }
  return "main";
};

const pathExists = (candidate: string): boolean => {
  try {
    fs.lstatSync(candidate);
    return true;
  } catch {
    return false;
  }
};

const isGitIgnored = (rootPath: string, relativePath: string): boolean =>
  runGit(rootPath, ["check-ignore", "-q", relativePath]).ok;

/**
 * Symlinks the project's present, gitignored dependency caches into the new
 * worktree so `node_modules`/`.venv`/`target` are shared without a reinstall.
 */
export const linkDependencyDirs = (
  rootPath: string,
  worktreePath: string,
): readonly string[] => {
  const linked: string[] = [];
  for (const relativePath of DEPENDENCY_DIR_LINKS) {
    const source = path.join(rootPath, relativePath);
    const target = path.join(worktreePath, relativePath);
    if (!pathExists(source) || pathExists(target)) {
      continue;
    }
    if (!isGitIgnored(rootPath, relativePath)) {
      continue;
    }
    try {
      fs.mkdirSync(path.dirname(target), { recursive: true });
      fs.symlinkSync(source, target, "dir");
      linked.push(relativePath);
    } catch {
      // A failed convenience symlink must never block Mission creation.
    }
  }
  return linked;
};

const allocateSlug = (input: {
  readonly baseSlug: string;
  readonly projectRootPath: string;
  readonly projectWorktreesDir: string;
  readonly takenBranches: readonly string[];
  readonly takenSlugs: readonly string[];
}): string | null => {
  for (let attempt = 0; attempt < MAX_SLUG_ATTEMPTS; attempt += 1) {
    const slug = attempt === 0 ? input.baseSlug : `${input.baseSlug}-${attempt + 1}`;
    const branch = `sakti/${slug}`;
    const worktreePath = path.join(input.projectWorktreesDir, slug);
    const collides =
      input.takenSlugs.includes(slug) ||
      input.takenBranches.includes(branch) ||
      branchExists(input.projectRootPath, branch) ||
      pathExists(worktreePath);
    if (!collides) {
      return slug;
    }
  }
  return null;
};

export type PreviewMissionWorktreeResult =
  | {
      readonly ok: true;
      readonly branch: string;
      readonly slug: string;
      readonly worktreePath: string;
      readonly baseBranch: string;
    }
  | {
      readonly ok: false;
      readonly reason: WorktreeFailureReason;
      readonly message: string;
    };

/**
 * Validates the project git repo/HEAD and computes the collision-free branch
 * and worktree path without touching the filesystem.
 */
export const previewMissionWorktree = (
  input: CreateMissionWorktreeInput,
): PreviewMissionWorktreeResult => {
  if (!isGitRepository(input.projectRootPath)) {
    return {
      message: `${input.projectRootPath} is not a git repository`,
      ok: false,
      reason: "not_git_repo",
    };
  }
  if (!isGitRepositoryWithHead(input.projectRootPath)) {
    return {
      message: `${input.projectRootPath} has no commits yet`,
      ok: false,
      reason: "no_head",
    };
  }

  const projectWorktreesDir = path.join(
    input.worktreesRoot,
    input.projectId.replaceAll(/[^A-Za-z0-9._-]+/gu, "-"),
  );
  const slug = allocateSlug({
    baseSlug: missionSlug(input.missionName),
    projectRootPath: input.projectRootPath,
    projectWorktreesDir,
    takenBranches: input.takenBranches ?? [],
    takenSlugs: input.takenSlugs ?? [],
  });
  if (slug === null) {
    return {
      message: `cannot allocate a worktree slug for ${input.missionName}`,
      ok: false,
      reason: "branch_taken",
    };
  }

  const branch = `sakti/${slug}`;
  const worktreePath = path.join(projectWorktreesDir, slug);
  const baseBranch = resolveBaseBranch(input.projectRootPath, input.baseBranch ?? null);
  return {
    baseBranch,
    branch,
    ok: true,
    slug,
    worktreePath,
  };
};

/**
 * Allocates `<worktreesRoot>/<projectId>/<slug>` on `sakti/<slug>` from the
 * project's current HEAD, auto-suffixing `-2`, `-3`… on any collision.
 */
export const createMissionWorktree = (
  input: CreateMissionWorktreeInput,
): CreateMissionWorktreeResult => {
  const preview = previewMissionWorktree(input);
  if (!preview.ok) {
    return preview;
  }

  const projectWorktreesDir = path.dirname(preview.worktreePath);
  try {
    fs.mkdirSync(projectWorktreesDir, { recursive: true });
  } catch (error) {
    return {
      message: `cannot create ${projectWorktreesDir}: ${String(error)}`,
      ok: false,
      reason: "git_failed",
    };
  }

  const startPoint =
    input.baseBranch !== null && input.baseBranch !== undefined && input.baseBranch.length > 0
      ? preview.baseBranch
      : (resolveCurrentBranch(input.projectRootPath) ?? "HEAD");
  const added = runGit(input.projectRootPath, [
    "worktree",
    "add",
    "-b",
    preview.branch,
    preview.worktreePath,
    startPoint,
  ]);
  if (!added.ok) {
    return {
      message: added.stderr,
      ok: false,
      reason: "git_failed",
    };
  }

  return {
    baseBranch: preview.baseBranch,
    branch: preview.branch,
    linkedDependencyDirs: linkDependencyDirs(input.projectRootPath, preview.worktreePath),
    ok: true,
    slug: preview.slug,
    worktreePath: preview.worktreePath,
  };
};

/**
 * Deterministic `git merge --no-ff` of a Mission branch into the project's
 * current branch. Any failure immediately runs `git merge --abort` so `main`
 * is left pristine for the retry after the in-worktree recovery turn.
 */
export const mergeMissionBranch = (input: {
  readonly projectRootPath: string;
  readonly branch: string;
}): MergeMissionResult => {
  if (!hasCleanWorktree(input.projectRootPath)) {
    return {
      conflicts: [],
      message:
        "the project working tree has uncommitted changes; commit or stash them before merging",
      ok: false,
      reason: "dirty_root",
    };
  }

  const merged = runGit(input.projectRootPath, ["merge", "--no-ff", "--no-edit", input.branch]);
  if (merged.ok) {
    return { branch: input.branch, ok: true };
  }

  const conflicts = listUnmergedPaths(input.projectRootPath);
  // Keep `main` pristine: a partially merged tree would poison every later
  // Mission merge (and the retry this ticket expects).
  runGit(input.projectRootPath, ["merge", "--abort"]);
  const conflicted = conflicts.length > 0;
  const failureDetail = merged.stderr.length > 0 ? merged.stderr : "git merge failed";
  return {
    conflicts,
    message: conflicted
      ? `merge conflict in ${conflicts.length} file(s): ${conflicts.join(", ")}`
      : failureDetail,
    ok: false,
    reason: conflicted ? "merge_conflict" : "git_failed",
  };
};

/** Renames a Mission branch (only while it is still safe, i.e. in `specify`). */
export const renameMissionBranch = (input: {
  readonly worktreePath: string;
  readonly from: string | null;
  readonly to: string;
}): { readonly ok: boolean; readonly message?: string } => {
  if (input.from === null || input.from === input.to) {
    return { ok: true };
  }
  const result = runGit(input.worktreePath, ["branch", "-m", input.from, input.to]);
  return result.ok ? { ok: true } : { message: result.stderr, ok: false };
};

/**
 * Removes a Mission's worktree directory while keeping its `sakti/<slug>`
 * branch ref and SQLite transcript intact. The worktree's cached `codedb`
 * index goes with it, unless the path is the project checkout itself.
 */
export const archiveMissionWorktree = (input: {
  readonly projectRootPath: string;
  readonly worktreePath: string | null;
}): ArchiveMissionWorktreeResult => {
  if (input.worktreePath === null || !pathExists(input.worktreePath)) {
    return { ok: true };
  }
  const removed = runGit(input.projectRootPath, [
    "worktree",
    "remove",
    "--force",
    input.worktreePath,
  ]);
  // Prune stale administrative entries either way: a half-removed worktree
  // must not block the next Mission allocation.
  runGit(input.projectRootPath, ["worktree", "prune"]);
  if (path.resolve(input.worktreePath) !== path.resolve(input.projectRootPath)) {
    // An archived Mission leaves no index cache behind; the project checkout's
    // own warm index is shared, never pruned.
    pruneCodedbIndex(input.worktreePath);
  }
  if (removed.ok || !pathExists(input.worktreePath)) {
    return { ok: true };
  }
  return { message: removed.stderr, ok: false };
};
