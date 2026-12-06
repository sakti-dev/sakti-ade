import type { FileDiffDto, FileDiffScope } from "../protocol.ts";
import { runGit } from "../worktree/git.ts";

/**
 * Unified diffs for the File tab's **File / Diff** toggle: the uncommitted
 * working-tree change of one file, or the file's change on a Mission branch
 * (`<baseBranch>..HEAD`).
 */

const DEV_NULL = "/dev/null";

const isUntracked = (root: string, relativePath: string): boolean =>
  !runGit(root, ["ls-files", "--error-unmatch", "--", relativePath]).ok;

/** Counts `+`/`-` lines, skipping the `+++`/`---` file headers. */
export const countDiffChanges = (
  unified: string
): { readonly additions: number; readonly deletions: number } => {
  let additions = 0;
  let deletions = 0;
  for (const line of unified.split("\n")) {
    if (line.startsWith("+++") || line.startsWith("---")) {
      continue;
    }
    if (line.startsWith("+")) {
      additions += 1;
    } else if (line.startsWith("-")) {
      deletions += 1;
    }
  }
  return { additions, deletions };
};

const workingTreeDiff = (root: string, relativePath: string): string => {
  const tracked = runGit(root, [
    "diff",
    "--no-color",
    "--no-ext-diff",
    "--",
    relativePath,
  ]).stdout;
  if (tracked.length > 0) {
    return tracked;
  }
  if (!isUntracked(root, relativePath)) {
    return "";
  }
  // Untracked files have no index entry: diff them against an empty file.
  return runGit(root, [
    "diff",
    "--no-color",
    "--no-ext-diff",
    "--no-index",
    "--",
    DEV_NULL,
    relativePath,
  ]).stdout;
};

const branchDiff = (
  root: string,
  relativePath: string,
  baseBranch: string
): string =>
  runGit(root, [
    "diff",
    "--no-color",
    "--no-ext-diff",
    `${baseBranch}..HEAD`,
    "--",
    relativePath,
  ]).stdout;

export interface FileDiffInput {
  readonly root: string;
  readonly relativePath: string;
  readonly workspaceId: string;
  readonly scope: FileDiffScope;
  /** Resolved base branch for `scope=branch`; `null` when unknown. */
  readonly baseBranch: string | null;
}

/** Reads the requested diff; an empty `unified` means "no changes". */
export const readWorkspaceFileDiff = (input: FileDiffInput): FileDiffDto => {
  const branchScope = input.scope === "branch";
  const unified = branchScope
    ? input.baseBranch === null
      ? ""
      : branchDiff(input.root, input.relativePath, input.baseBranch)
    : workingTreeDiff(input.root, input.relativePath);
  const { additions, deletions } = countDiffChanges(unified);
  return {
    additions,
    baseBranch: branchScope ? input.baseBranch : null,
    deletions,
    path: input.relativePath,
    scope: input.scope,
    unified,
    workspaceId: input.workspaceId,
  };
};
