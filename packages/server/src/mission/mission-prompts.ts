/**
 * Prompt framing for the Mission lifecycle. Every Mission phase is a separate
 * ACP turn with an explicit role brief, so the harness never has to infer
 * whether it is specifying, building, reviewing, or repairing a merge.
 */

/** Bounded adversarial-review loop before a Mission is handed to the user. */
export const MAX_REVIEW_ROUNDS = 3;

/** Marker the Adversarial Review turn must end with. */
export const REVIEW_VERDICT_PASS = "REVIEW_VERDICT: PASS";
export const REVIEW_VERDICT_ISSUES = "REVIEW_VERDICT: ISSUES";

/** Cap on the diff handed to the review session (tokens are finite). */
const MAX_DIFF_CHARS = 60_000;

export interface MissionPromptContext {
  readonly name: string;
  readonly goal: string;
  readonly branchName: string | null;
  readonly baseBranch: string;
  readonly worktreePath: string | null;
  readonly specSummary: string | null;
}

const missionHeader = (context: MissionPromptContext): string =>
  [
    `Mission: ${context.name}`,
    `Goal: ${context.goal}`,
    context.branchName === null ? "" : `Branch: ${context.branchName}`,
    context.worktreePath === null ? "" : `Worktree: ${context.worktreePath}`,
  ]
    .filter((line) => line.length > 0)
    .join("\n");

/** `specify` phase: turn the goal into a concrete plan for approval. */
export const buildSpecifyPrompt = (context: MissionPromptContext): string =>
  [
    missionHeader(context),
    "",
    "You are the Specify agent for this Mission. Work only inside the Mission worktree.",
    "1. Inspect the repository and the code the goal touches.",
    "2. Produce a concrete, ordered implementation plan with the files you expect to change and the checks you will run.",
    "3. Do not implement the change yet.",
    '4. Finish by calling the `transition_mission` tool with `{ "to": "build", "specSummary": "<your plan>" }` so the user can approve the build.',
  ].join("\n");

/** `build` phase: implement the approved spec. */
export const buildBuildPrompt = (
  context: MissionPromptContext,
  findings?: string | undefined
): string =>
  [
    missionHeader(context),
    "",
    "You are the Build agent for this Mission. Work only inside the Mission worktree and keep the change scoped to the approved spec.",
    "",
    "Approved spec:",
    context.specSummary ?? "(no spec summary recorded)",
    ...(findings === undefined || findings.trim().length === 0
      ? []
      : [
          "",
          "Adversarial review findings to fix before re-review:",
          findings.trim(),
        ]),
    "",
    "Implement the change, run the relevant checks, and commit your work on the Mission branch.",
    'Finish by calling the `transition_mission` tool with `{ "to": "review" }`.',
  ].join("\n");

/**
 * In Progress → review: a fresh, zero-history session receives ONLY the spec
 * summary, the branch diff, and the worktree path, so it cannot inherit the
 * build agent's assumptions.
 */
export const buildReviewPrompt = (input: {
  readonly specSummary: string | null;
  readonly diff: string;
  readonly worktreePath: string | null;
  readonly round: number;
  readonly maxRounds: number;
}): string => {
  const diff =
    input.diff.length > MAX_DIFF_CHARS
      ? `${input.diff.slice(0, MAX_DIFF_CHARS)}\n[diff truncated]`
      : input.diff;
  return [
    "You are the Adversarial Review agent for a Mission. You have no prior conversation: judge only what is below.",
    "",
    `Review round ${input.round} of ${input.maxRounds}.`,
    input.worktreePath === null ? "" : `Worktree: ${input.worktreePath}`,
    "",
    "Spec the build was supposed to satisfy:",
    input.specSummary ?? "(no spec summary recorded)",
    "",
    "Diff against the base branch:",
    diff.trim().length === 0 ? "(empty diff)" : diff,
    "",
    "Hunt for correctness bugs, missed requirements, weak error handling, and missing tests. Be concrete: cite file and line.",
    `If the change is sound, end your reply with exactly \`${REVIEW_VERDICT_PASS}\`.`,
    `If it needs work, end your reply with exactly \`${REVIEW_VERDICT_ISSUES}\` followed by a numbered list of actionable findings.`,
  ]
    .filter((line) => line.length > 0)
    .join("\n");
};

/** In Review recovery: one turn inside the worktree to absorb the base branch. */
export const buildConflictRecoveryPrompt = (input: {
  readonly branchName: string | null;
  readonly baseBranch: string;
  readonly worktreePath: string | null;
  readonly conflicts: readonly string[];
}): string =>
  [
    `You are the Build agent repairing a failed merge of ${input.branchName ?? "this Mission branch"} into ${input.baseBranch}.`,
    input.worktreePath === null ? "" : `Worktree: ${input.worktreePath}`,
    "",
    `Merging into ${input.baseBranch} conflicted in:`,
    input.conflicts.length === 0
      ? "(git did not report unmerged paths)"
      : input.conflicts.map((file) => `- ${file}`).join("\n"),
    "",
    `Inside this worktree, merge (or rebase onto) the latest ${input.baseBranch} and resolve every conflict.`,
    "Keep the Mission's intent, re-run the relevant checks, commit the resolution, and report what you changed.",
    "Do not push and do not touch the project root working tree.",
  ]
    .filter((line) => line.length > 0)
    .join("\n");

export type ReviewVerdict = "pass" | "issues";

/**
 * Reads the review verdict marker from the review turn's streamed text.
 * Missing/ambiguous markers count as `issues`: the safe default is to keep
 * iterating rather than to merge an unreviewed branch.
 */
export const parseReviewVerdict = (text: string): ReviewVerdict => {
  const issuesAt = text.lastIndexOf(REVIEW_VERDICT_ISSUES);
  const passAt = text.lastIndexOf(REVIEW_VERDICT_PASS);
  if (passAt === -1 && issuesAt === -1) {
    return "issues";
  }
  return passAt > issuesAt ? "pass" : "issues";
};

/** Review text with the verdict marker stripped, for the build findings turn. */
export const extractReviewFindings = (text: string): string =>
  text
    .replaceAll(REVIEW_VERDICT_ISSUES, "")
    .replaceAll(REVIEW_VERDICT_PASS, "")
    .trim();
