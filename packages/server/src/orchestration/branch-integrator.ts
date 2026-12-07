import { randomUUID } from "node:crypto";
import fs from "node:fs";
import path from "node:path";

import {
  gitDiffStat,
  isGitRepositoryWithHead,
  listUnmergedPaths,
  resolveCurrentBranch,
  runGit,
} from "../worktree/git.ts";
import { linkDependencyDirs } from "../worktree/worktree-manager.ts";

/**
 * Git seam for Phase 2 inner orchestration: every worker attempt gets its own
 * `sakti/w/...` branch and worktree, and finished attempts are merged into the
 * Mission branch one at a time behind the scheduler's per-Mission semaphore.
 *
 * Every helper returns a structured result instead of throwing so the
 * scheduler can choose between retry, circuit break, and conflict recovery.
 */

/** Worker worktrees live inside the project root so git keeps one object store. */
const WORKER_WORKTREES_RELATIVE_DIR = path.join(".sakti-worktrees", "workers");
const WORKER_BRANCH_PREFIX = "sakti/w";
const WORKER_SHORT_ID_LENGTH = 8;
const MAX_SLUG_LENGTH = 40;
const SLUG_FALLBACK = "task";
const UNCOMMITTED_WORKER_COMMIT_MESSAGE = "chore(worker): commit task changes";

/** Filesystem/git-safe worker suffix, e.g. `auth-store` from `auth store`. */
export const workerSlug = (taskKey: string): string => {
  const slug = taskKey
    .toLowerCase()
    .replaceAll(/[^a-z0-9]+/gu, "-")
    .replaceAll(/^-+|-+$/gu, "")
    .slice(0, MAX_SLUG_LENGTH);
  return slug.length > 0 ? slug : SLUG_FALLBACK;
};

const pathExists = (candidate: string): boolean => {
  try {
    fs.lstatSync(candidate);
    return true;
  } catch {
    return false;
  }
};

const readRangeFiles = (dir: string, base: string, head: string): readonly string[] => {
  const result = runGit(dir, ["diff", "--name-only", `${base}..${head}`]);
  if (!result.ok) {
    return [];
  }
  return result.stdout
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
};

/** Commits whatever the worker left behind so its attempt is mergeable. */
const commitDirtyWorker = (
  worktreePath: string,
): { readonly ok: boolean; readonly message?: string } => {
  const status = runGit(worktreePath, ["status", "--porcelain"]);
  if (!status.ok) {
    return { message: status.stderr, ok: false };
  }
  if (status.stdout.trim().length === 0) {
    return { ok: true };
  }

  const staged = runGit(worktreePath, ["add", "-A"]);
  if (!staged.ok) {
    return { message: staged.stderr, ok: false };
  }
  const committed = runGit(worktreePath, ["commit", "-m", UNCOMMITTED_WORKER_COMMIT_MESSAGE]);
  return committed.ok ? { ok: true } : { message: committed.stderr, ok: false };
};

const checkoutMissionBranch = (
  missionWorktreePath: string,
  missionBranch: string,
): { readonly ok: boolean; readonly message?: string } => {
  if (resolveCurrentBranch(missionWorktreePath) === missionBranch) {
    return { ok: true };
  }
  const checkedOut = runGit(missionWorktreePath, ["checkout", missionBranch]);
  return checkedOut.ok ? { ok: true } : { message: checkedOut.stderr, ok: false };
};

export interface AllocateWorkerWorktreeInput {
  readonly projectRoot: string;
  readonly missionBranch: string;
  readonly taskKey: string;
  readonly attemptNumber: number;
}

export type AllocateWorkerWorktreeResult =
  | { readonly ok: true; readonly branch: string; readonly worktreePath: string }
  | { readonly ok: false; readonly message: string };

/**
 * Creates `sakti/w/<slug>-<attempt>-<shortId>` from `missionBranch` plus a
 * worktree for it under `<projectRoot>/.sakti-worktrees/workers/`, with the
 * project's dependency caches symlinked in.
 */
export const allocateWorkerWorktree = (
  input: AllocateWorkerWorktreeInput,
): AllocateWorkerWorktreeResult => {
  if (!isGitRepositoryWithHead(input.projectRoot)) {
    return { message: `${input.projectRoot} is not a git repository with commits`, ok: false };
  }
  if (!Number.isInteger(input.attemptNumber) || input.attemptNumber < 1) {
    return {
      message: `attemptNumber must be a positive integer (received ${input.attemptNumber})`,
      ok: false,
    };
  }

  const shortId = randomUUID().replaceAll("-", "").slice(0, WORKER_SHORT_ID_LENGTH);
  const suffix = `${workerSlug(input.taskKey)}-${input.attemptNumber}-${shortId}`;
  const branch = `${WORKER_BRANCH_PREFIX}/${suffix}`;
  const worktreePath = path.join(input.projectRoot, WORKER_WORKTREES_RELATIVE_DIR, suffix);

  try {
    fs.mkdirSync(path.dirname(worktreePath), { recursive: true });
  } catch (error) {
    return { message: `cannot create ${path.dirname(worktreePath)}: ${String(error)}`, ok: false };
  }

  const added = runGit(input.projectRoot, [
    "worktree",
    "add",
    "-b",
    branch,
    worktreePath,
    input.missionBranch,
  ]);
  if (!added.ok) {
    return { message: added.stderr, ok: false };
  }

  linkDependencyDirs(input.projectRoot, worktreePath);
  return { branch, ok: true, worktreePath };
};

export interface IntegrateWorkerAttemptInput {
  readonly missionWorktreePath: string;
  readonly missionBranch: string;
  readonly workerWorktreePath: string;
  readonly workerBranch: string;
  readonly baseCommitSha: string;
}

export type IntegrateWorkerAttemptResult =
  | {
      readonly ok: true;
      readonly conflicted: false;
      readonly commitSha: string;
      readonly mergeCommitSha: string;
      readonly changedFiles: readonly string[];
      readonly diffStatText: string;
    }
  | {
      readonly ok: false;
      readonly conflicted: boolean;
      readonly conflictPaths: readonly string[];
      readonly commitSha: string;
      readonly changedFiles: readonly string[];
      readonly diffStatText: string;
      readonly message: string;
    };

/**
 * Merges one worker attempt into the Mission branch: commits anything the
 * worker left uncommitted, records the attempt's commit and diff artifacts,
 * then `git merge --no-ff`. A conflicted merge is aborted so the Mission
 * worktree stays pristine for retry or conflict recovery.
 */
export const integrateWorkerAttempt = (
  input: IntegrateWorkerAttemptInput,
): IntegrateWorkerAttemptResult => {
  const commit = commitDirtyWorker(input.workerWorktreePath);
  if (!commit.ok) {
    return {
      changedFiles: [],
      commitSha: "",
      conflictPaths: [],
      conflicted: false,
      diffStatText: "",
      message: commit.message ?? "cannot commit worker changes",
      ok: false,
    };
  }

  const head = runGit(input.workerWorktreePath, ["rev-parse", "HEAD"]);
  if (!head.ok) {
    return {
      changedFiles: [],
      commitSha: "",
      conflictPaths: [],
      conflicted: false,
      diffStatText: "",
      message: head.stderr,
      ok: false,
    };
  }
  const commitSha = head.stdout.trim();
  const changedFiles = readRangeFiles(
    input.workerWorktreePath,
    input.baseCommitSha,
    commitSha,
  );
  const diffStatText =
    gitDiffStat(input.workerWorktreePath, input.baseCommitSha, commitSha) ?? "";

  const onMissionBranch = checkoutMissionBranch(input.missionWorktreePath, input.missionBranch);
  if (!onMissionBranch.ok) {
    return {
      changedFiles,
      commitSha,
      conflictPaths: [],
      conflicted: false,
      diffStatText,
      message: onMissionBranch.message ?? `cannot check out ${input.missionBranch}`,
      ok: false,
    };
  }

  const merged = runGit(input.missionWorktreePath, [
    "merge",
    "--no-ff",
    "--no-edit",
    input.workerBranch,
  ]);
  if (!merged.ok) {
    const conflictPaths = listUnmergedPaths(input.missionWorktreePath);
    runGit(input.missionWorktreePath, ["merge", "--abort"]);
    return {
      changedFiles,
      commitSha,
      conflictPaths,
      conflicted: conflictPaths.length > 0,
      diffStatText,
      message:
        conflictPaths.length > 0
          ? `merge conflict in ${conflictPaths.length} file(s): ${conflictPaths.join(", ")}`
          : merged.stderr,
      ok: false,
    };
  }

  const mergedHead = runGit(input.missionWorktreePath, ["rev-parse", "HEAD"]);
  return {
    changedFiles,
    commitSha,
    conflicted: false,
    diffStatText,
    mergeCommitSha: mergedHead.ok ? mergedHead.stdout.trim() : "",
    ok: true,
  };
};

export interface RemoveWorkerWorktreeInput {
  readonly projectRoot: string;
  readonly workerWorktreePath: string;
  readonly workerBranch: string;
  /**
   * Keeps `workerBranch` after the checkout is dropped; `max` mode keeps a
   * conflicted slice around for the final `wire` task to inspect.
   */
  readonly keepBranch?: boolean;
}

/** Drops a worker worktree and its branch; both steps are best-effort. */
export const removeWorkerWorktree = (
  input: RemoveWorkerWorktreeInput,
): { readonly ok: boolean; readonly message?: string } => {
  let message: string | undefined;
  if (pathExists(input.workerWorktreePath)) {
    const removed = runGit(input.projectRoot, [
      "worktree",
      "remove",
      "--force",
      input.workerWorktreePath,
    ]);
    if (!removed.ok) {
      message = removed.stderr;
    }
  }
  runGit(input.projectRoot, ["worktree", "prune"]);
  if (input.keepBranch !== true) {
    // A branch still checked out elsewhere keeps its ref; that is fine, the
    // attempt's commits are already in the Mission branch.
    runGit(input.projectRoot, ["branch", "-D", input.workerBranch]);
  }
  return message === undefined ? { ok: true } : { message, ok: false };
};
