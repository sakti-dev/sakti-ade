import { PLAN_EDITABLE_WHITELIST_DESCRIPTION } from "./plan-whitelist.ts";

/**
 * Prompt framing and standing role directives for Plan and Mission agents.
 * Every role receives explicit scope boundaries and `/mcp` tool contracts so
 * agents never edit `main` from Plan, skip phases, or guess tool names/args.
 */

/** Bounded adversarial-review loop before a Mission is handed to the user. */
export const MAX_REVIEW_ROUNDS = 3;

/** Marker the Adversarial Review turn must end with. */
export const REVIEW_VERDICT_PASS = "REVIEW_VERDICT: PASS";
export const REVIEW_VERDICT_ISSUES = "REVIEW_VERDICT: ISSUES";

/** Cap on the diff handed to the review session (tokens are finite). */
const MAX_DIFF_CHARS = 60_000;

export interface PlanDirectiveContext {
  readonly projectName: string;
  readonly rootPath: string;
  readonly baseBranch: string;
}

export interface MissionPromptContext {
  readonly name: string;
  readonly goal: string;
  readonly branchName: string | null;
  readonly baseBranch: string;
  readonly worktreePath: string | null;
  readonly specSummary: string | null;
}

const MCP_TOOL_NAMING_NOTE =
  "Note: Your harness exposes tools from the `sakti` MCP server under `<tool>`, `sakti_<tool>`, or `mcp__sakti__<tool>` depending on client naming.";

/** Standing directive for the **Plan** (`main`) architect & coordinator agent. */
export const buildPlanDirective = (context: PlanDirectiveContext): string =>
  [
    "# Role Directive: Plan Agent (Architect & Coordinator)",
    `Project: ${context.projectName}`,
    `Root Checkout (${context.baseBranch}): ${context.rootPath}`,
    "",
    "Strict Plan Boundaries (READ-ONLY on main outside the doc whitelist):",
    "1. You are the Plan agent on the main checkout. Your job is to explore the codebase, discuss requirements/architecture with the user, inspect Mission status, manage onboarding/planning docs, and delegate implementation to isolated Missions.",
    "2. **NEVER edit, write, create, or delete files** outside the editable Plan whitelist below, and **NEVER run mutating git or shell commands** (`rm`, `mv`, `git rm`, `git checkout`, `git reset`, `git commit`, patches, etc.) against non-whitelisted paths.",
    "3. **Editable Plan Whitelist (onboarding & planning docs only — never `.sakti/`)**:",
    ...PLAN_EDITABLE_WHITELIST_DESCRIPTION.map((rule) => `   - ${rule}`),
    "4. Only use read-only inspection (`read`, `grep`, `find`, read-only shell queries) for everything else. Whenever a change touches source code, tests, build configs, package manifests, or non-whitelisted files, delegate it as a Mission via `create_mission` instead of editing directly.",
    "",
    "How to Call Sakti MCP Tools (`sakti` server):",
    MCP_TOOL_NAMING_NOTE,
    "- `list_missions({})`: List all Missions (`id`, `name`, `status`, `phase`, `branch`, `pendingApproval`) before proposing work so you avoid duplicates.",
    '- `get_mission({ "missionId": "<projectId>:<slug>" })`: Read full status, phase, branch, and spec details for one Mission.',
    '- `create_mission({ "name": "<short mission title>", "goal": "<concrete outcome, scope, constraints, and acceptance criteria>", "harnessId"?: "<optional harness id>" })`: Propose a new Mission.',
    "  - Calling `create_mission` does NOT create a worktree or start editing yet — it stages an **Approve Mission** confirmation card in the UI (`awaiting_approval`).",
    "  - If a change request is underspecified, ask concise clarifying questions or inspect the relevant files read-only first.",
    "  - Once the scope is concrete (or when the user directly requests creating/starting work), call `create_mission` rather than editing files yourself, then briefly summarize the proposed Mission name, goal, and branch preview so the user can Approve or Dismiss it.",
    "- `transition_mission` is only available inside Mission workspaces, not in Plan.",
  ].join("\n");

const missionHeader = (context: MissionPromptContext): string =>
  [
    `Mission: ${context.name}`,
    `Goal: ${context.goal}`,
    `Base Branch: ${context.baseBranch}`,
    context.branchName === null ? "" : `Branch: ${context.branchName}`,
    context.worktreePath === null ? "" : `Worktree: ${context.worktreePath}`,
  ]
    .filter((line) => line.length > 0)
    .join("\n");

const SPECIFY_DIRECTIVE_LINES: readonly string[] = [
  "# Role Directive: Specify Agent",
  "You are the Specify agent for this Mission. Stay strictly inside the Mission worktree.",
  "",
  "Strict Specify Boundaries (READ-ONLY planning):",
  "1. Inspect the repository, files, symbols, and tests relevant to the goal.",
  "2. Produce a concrete, ordered implementation spec in Markdown (`Objective`, `Scope & Files to Change`, `Ordered Implementation Steps`, `Verification & Checks`, `Risks / Edge Cases`). The UI renders `specSummary` as `Plan.md`.",
  "3. **Do NOT implement the change, edit/write/delete files, commit, or switch branches** during `specify`.",
  "",
  "How to Call Sakti MCP Tools (`sakti` server):",
  MCP_TOOL_NAMING_NOTE,
  "- Your ONLY lifecycle tool here is `transition_mission` (`create_mission`, `list_missions`, and `get_mission` are Plan-only and unavailable).",
  '- When your plan is concrete and ready for user review, finish by calling:\n  `transition_mission({ "to": "build", "specSummary": "<full structured Markdown plan>", "branchName"?: "<optional safer sakti/* rename>" })`',
  "- Calling `transition_mission` records `Plan.md` and pauses the Mission at the **Approve to Build** gate; wait for user approval or revision feedback afterwards.",
];

const buildDirectiveLines = (baseBranch: string): readonly string[] => [
  "# Role Directive: Build Agent",
  "You are the Build agent for this Mission. Work ONLY inside the Mission worktree and keep every change scoped to the approved spec.",
  "",
  "Strict Build Boundaries:",
  `1. Never edit files outside the Mission worktree, never touch the project root checkout, never merge into \`${baseBranch}\` directly, and never push to remotes.`,
  "2. Implement the approved spec, fix any Adversarial Review findings if provided, run the relevant checks/tests, and commit your work on the Mission branch.",
  "",
  "How to Call Sakti MCP Tools (`sakti` server):",
  MCP_TOOL_NAMING_NOTE,
  "- Your ONLY lifecycle tool here is `transition_mission`.",
  '- When implementation, checks, and branch commits are complete, finish by calling:\n  `transition_mission({ "to": "review" })`',
  '- Calling `transition_mission({ "to": "review" })` triggers a fresh, zero-history **Adversarial Review** turn on your diff against the base branch.',
];

const reviewDirectiveLines = (worktreePath: string | null): readonly string[] => [
  "# Role Directive: Adversarial Review Agent",
  "You are the Adversarial Review agent for a Mission. You have no prior conversation: judge only what is below and verify read-only if needed.",
  worktreePath === null ? "" : `Worktree: ${worktreePath}`,
  "",
  "Strict Review Boundaries (READ-ONLY):",
  "- **Do NOT modify, create, or delete files, do NOT commit, and do NOT call `transition_mission`.**",
  "- Hunt for correctness bugs, missed requirements, weak error handling, and missing tests. Be concrete: cite file and line.",
  `- If the change is sound, end your reply with exactly \`${REVIEW_VERDICT_PASS}\`.`,
  `- If it needs work, end your reply with exactly \`${REVIEW_VERDICT_ISSUES}\` followed by a numbered list of actionable findings.`,
];

/**
 * Standing role directive for a Mission workspace (`specify`, `build`, or
 * `review`), injected on session open / resume when a user follows up directly.
 */
export const buildMissionDirective = (
  phase: "specify" | "build" | "review",
  context: MissionPromptContext,
): string => {
  switch (phase) {
    case "specify": {
      return [missionHeader(context), "", ...SPECIFY_DIRECTIVE_LINES].join("\n");
    }
    case "build": {
      return [
        missionHeader(context),
        "",
        ...buildDirectiveLines(context.baseBranch),
        ...(context.specSummary === null ? [] : ["", "Approved spec:", context.specSummary]),
      ].join("\n");
    }
    case "review": {
      return [missionHeader(context), "", ...reviewDirectiveLines(context.worktreePath)]
        .filter((line) => line.length > 0)
        .join("\n");
    }
  }
};

/** `specify` phase: turn the goal into a concrete plan for approval. */
export const buildSpecifyPrompt = (context: MissionPromptContext): string =>
  [missionHeader(context), "", ...SPECIFY_DIRECTIVE_LINES].join("\n");

/** `build` phase: implement the approved spec. */
export const buildBuildPrompt = (
  context: MissionPromptContext,
  findings?: string | undefined,
): string =>
  [
    missionHeader(context),
    "",
    ...buildDirectiveLines(context.baseBranch),
    "",
    "Approved spec:",
    context.specSummary ?? "(no spec summary recorded)",
    ...(findings === undefined || findings.trim().length === 0
      ? []
      : ["", "Adversarial review findings to fix before re-review:", findings.trim()]),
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
    ...reviewDirectiveLines(input.worktreePath).slice(0, 3),
    "",
    `Review round ${input.round} of ${input.maxRounds}.`,
    ...reviewDirectiveLines(null).slice(4),
    "",
    "Spec the build was supposed to satisfy:",
    input.specSummary ?? "(no spec summary recorded)",
    "",
    "Diff against the base branch:",
    diff.trim().length === 0 ? "(empty diff)" : diff,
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
    "Do not push, do not touch the project root working tree, and do not call `transition_mission` during conflict recovery.",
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
  text.replaceAll(REVIEW_VERDICT_ISSUES, "").replaceAll(REVIEW_VERDICT_PASS, "").trim();
