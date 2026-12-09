import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

/**
 * Thin, synchronous git seam used by the Mission worktree manager. Every
 * helper degrades to a boolean/`null` instead of throwing so callers can map
 * git failures onto structured Mission errors.
 */

const DEFAULT_GIT_TIMEOUT_MS = 15_000;

export interface GitOutcome {
  readonly ok: boolean;
  readonly stdout: string;
  readonly stderr: string;
}

export const runGit = (
  cwd: string,
  args: readonly string[],
  timeoutMs: number = DEFAULT_GIT_TIMEOUT_MS,
): GitOutcome => {
  try {
    const stdout = execFileSync("git", [...args], {
      cwd,
      encoding: "utf-8",
      stdio: ["ignore", "pipe", "pipe"],
      timeout: timeoutMs,
    });
    return { ok: true, stderr: "", stdout };
  } catch (error) {
    const failure = error as {
      readonly stderr?: string | Buffer;
      readonly stdout?: string | Buffer;
      readonly message?: string;
    };
    const stderr =
      typeof failure.stderr === "string"
        ? failure.stderr
        : (failure.stderr?.toString("utf-8") ?? failure.message ?? "git failed");
    const stdout =
      typeof failure.stdout === "string"
        ? failure.stdout
        : (failure.stdout?.toString("utf-8") ?? "");
    return { ok: false, stderr: stderr.trim(), stdout };
  }
};

/** True when `dir` is inside a git work tree at all (HEAD may be missing). */
export const isGitRepository = (dir: string): boolean => runGit(dir, ["rev-parse", "--git-dir"]).ok;

/** True when `dir` is a git repository with at least one commit. */
export const isGitRepositoryWithHead = (dir: string): boolean =>
  runGit(dir, ["rev-parse", "--verify", "HEAD"]).ok;

/** Currently checked-out branch, or `null` on a detached HEAD. */
export const resolveCurrentBranch = (dir: string): string | null => {
  const result = runGit(dir, ["rev-parse", "--abbrev-ref", "HEAD"]);
  if (!result.ok) {
    return null;
  }
  const branch = result.stdout.trim();
  return branch.length === 0 || branch === "HEAD" ? null : branch;
};

/** True when the working tree has no staged or unstaged changes. */
export const hasCleanWorktree = (dir: string): boolean => {
  const result = runGit(dir, ["status", "--porcelain"]);
  return result.ok && result.stdout.trim().length === 0;
};

export const branchExists = (dir: string, branch: string): boolean =>
  runGit(dir, ["rev-parse", "--verify", "--quiet", `refs/heads/${branch}`]).ok;

/** Lists local branches sorted by most recent commit, ensuring HEAD branch first if checked out. */
export const listLocalBranches = (dir: string): readonly string[] => {
  const result = runGit(dir, [
    "for-each-ref",
    "--sort=-committerdate",
    "--format=%(refname:short)",
    "refs/heads",
  ]);
  if (!result.ok) {
    return [];
  }
  const branches = result.stdout
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
  const current = resolveCurrentBranch(dir);
  if (current === null) {
    return branches;
  }
  return [current, ...branches.filter((branch) => branch !== current)];
};

/** Paths left unmerged by a conflicted merge (empty when none). */
export const listUnmergedPaths = (dir: string): readonly string[] => {
  const result = runGit(dir, ["diff", "--name-only", "--diff-filter=U"]);
  if (!result.ok) {
    return [];
  }
  return result.stdout
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
};

/** Diff `from..to` for the Adversarial Review prompt; empty when it fails. */
export const readRangeDiff = (dir: string, from: string, to: string): string => {
  const result = runGit(dir, ["diff", `${from}..${to}`]);
  return result.ok ? result.stdout : "";
};

/** Line budget for the `--stat` summary carried by Plan progress digests. */
const MAX_DIFF_STAT_LINES = 20;

/**
 * `git diff --stat <base>..<head>` summary of a Mission branch, bounded to
 * `MAX_DIFF_STAT_LINES` and `null` when git cannot produce one (missing
 * branch, no commits, detached history) so a progress digest never fails the
 * merge that already succeeded.
 */
export const gitDiffStat = (dir: string, baseBranch: string, headBranch: string): string | null => {
  const result = runGit(dir, ["diff", "--stat", `${baseBranch}..${headBranch}`]);
  if (!result.ok) {
    return null;
  }
  const lines = result.stdout
    .split("\n")
    .map((line) => line.trimEnd())
    .filter((line) => line.length > 0);
  if (lines.length === 0) {
    return null;
  }
  if (lines.length <= MAX_DIFF_STAT_LINES) {
    return lines.join("\n");
  }
  const omitted = lines.length - MAX_DIFF_STAT_LINES;
  return [...lines.slice(0, MAX_DIFF_STAT_LINES), `[${omitted} more lines truncated]`].join("\n");
};

const ONBOARDING_TRACKED_PATHS = [
  "AGENTS.md",
  ".gitignore",
  ".agents/sakti.json",
  ".agents/scripts.json",
  ".agents/missions",
] as const;

/**
 * Commits onboarding changes cleanly on user confirmation.
 * Greenfield repos (no HEAD yet) stage everything (`git add -A`); brownfield
 * repos stage only onboarding-owned paths so unrelated dirty WIP is untouched.
 */
export const commitOnboardingChanges = (
  dir: string,
  message: string,
): { readonly ok: boolean; readonly error?: string } => {
  const isRepo = runGit(dir, ["rev-parse", "--git-dir"]);
  if (!isRepo.ok) {
    return { ok: true };
  }
  const hasHead = runGit(dir, ["rev-parse", "--verify", "HEAD"]);
  if (hasHead.ok) {
    const existingPaths = ONBOARDING_TRACKED_PATHS.filter((rel) =>
      fs.existsSync(path.join(dir, rel)),
    );
    if (existingPaths.length === 0) {
      return { ok: true };
    }
    const staged = runGit(dir, ["add", "--", ...existingPaths]);
    if (!staged.ok) {
      return { error: staged.stderr || "git add failed", ok: false };
    }
  } else {
    const staged = runGit(dir, ["add", "-A"]);
    if (!staged.ok) {
      return { error: staged.stderr || "git add -A failed", ok: false };
    }
  }

  // Nothing staged to commit (e.g., already committed or no changes).
  const diff = runGit(dir, ["diff", "--cached", "--quiet"]);
  if (diff.ok) {
    return { ok: true };
  }

  const trimmedMessage = message.trim() || "chore: configure project onboarding";
  const committed = runGit(dir, ["commit", "-m", trimmedMessage]);
  if (!committed.ok) {
    return { error: committed.stderr || "git commit failed", ok: false };
  }
  return { ok: true };
};
