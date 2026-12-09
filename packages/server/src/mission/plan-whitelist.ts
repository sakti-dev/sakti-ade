import path from "node:path";

import { evaluateCodedbGuard, isShellExecuteTool } from "../codedb/codedb-guard.ts";
import type { WorkspaceKind } from "../protocol.ts";
import { isSpecifyEditablePath, missionSpecDirRelative } from "./spec-files.ts";

/**
 * Workspace & Mission-phase editability policy for ACP `session/request_permission`.
 * - **Plan** (`main`): may only edit onboarding/planning docs (`AGENTS.md`,
 *   `.agents/**`, root `*.md`, `docs/.../*.md`); never code.
 * - **Specify**: may only write Markdown spec/ticket files inside
 *   `.agents/missions/<slug>/`; the implementation handoff still goes through
 *   MCP `transition_mission({ to: "build", specSummary })`.
 * - **Verify** (`verify` turn): strictly read-only verification — file mutations
 *   and mutating shell commands are auto-rejected.
 * - **Onboarding**: unrestricted — it runs directly in the project root and must
 *   be able to initialize git, write `AGENTS.md` / `.agents/sakti.json` (or the
 *   legacy `.agents/scripts.json`), and run checks.
 * - **Build** & **Conflict Recovery**: unrestricted inside the Mission worktree.
 */

export const PLAN_EDITABLE_WHITELIST_DESCRIPTION: readonly string[] = [
  "Root-level Markdown docs & agent instructions: `AGENTS.md`, `CLAUDE.md`, `GEMINI.md`, `PRODUCT.md`, `DESIGN.md`, `GLOSSARY.md`, `README.md`, and other top-level `*.md` files.",
  "Agent config, skills, commands, rules, and references under `.agents/**`.",
  "Documentation and ADRs under `docs/**/*.md`.",
];

const FILE_MUTATION_TOOL_KINDS = new Set(["edit", "delete", "move"]);
const FILE_MUTATION_TOOL_NAMES = new Set([
  "create_file",
  "delete",
  "delete_file",
  "edit",
  "edit_file",
  "multi_edit",
  "patch",
  "remove_file",
  "replace_file_content",
  "search_replace",
  "write",
  "write_file",
  "write_to_file",
]);

const MUTATING_SHELL_PATTERN =
  /\b(?:rm|rmdir|mv|cp|git\s+(?:rm|mv|add|commit|reset|checkout|restore|clean|merge|rebase|cherry-pick)|chmod|chown|truncate|sed\s+-i|perl\s+-i|tee)\b|>>?|<<\s*\S+/u;

const PATH_INPUT_KEYS = [
  "filePath",
  "file_path",
  "path",
  "targetPath",
  "target_path",
  "target_file",
  "targetFile",
  "destination",
] as const;

const asRecord = (value: unknown): Record<string, unknown> =>
  typeof value === "object" && value !== null ? (value as Record<string, unknown>) : {};

const normalizePosix = (relativePath: string): string =>
  relativePath.split(path.sep).join("/").replace(/^\.\//u, "");

/**
 * True when `candidatePath` resolves inside `projectRoot` and matches the
 * Plan editable whitelist (`*.md` at repo root, `.agents/**`, or `docs/.../*.md`),
 * explicitly excluding `.git/**` and `node_modules/**`.
 */
export const isPlanEditablePath = (candidatePath: string, projectRoot: string): boolean => {
  const trimmed = candidatePath.trim();
  if (trimmed.length === 0) {
    return false;
  }
  const resolvedRoot = path.resolve(projectRoot);
  const resolvedTarget = path.resolve(resolvedRoot, trimmed);
  const relRaw = path.relative(resolvedRoot, resolvedTarget);
  if (relRaw.length === 0 || relRaw.startsWith("..") || path.isAbsolute(relRaw)) {
    return false;
  }
  const rel = normalizePosix(relRaw);
  const lower = rel.toLowerCase();
  if (
    lower === ".git" ||
    lower.startsWith(".git/") ||
    lower === "node_modules" ||
    lower.startsWith("node_modules/")
  ) {
    return false;
  }
  if (!rel.includes("/") && lower.endsWith(".md")) {
    return true;
  }
  if (lower === ".agents" || lower.startsWith(".agents/")) {
    return true;
  }
  if (lower.startsWith("docs/") && lower.endsWith(".md")) {
    return true;
  }
  return false;
};

/** Collects target file paths reported in an ACP permission/tool payload. */
export const extractTargetPathsFromTool = (input: {
  readonly params?: unknown;
  readonly knownRawInput?: unknown;
}): string[] => {
  const paths = new Set<string>();
  const addIfNonEmpty = (value: unknown): void => {
    if (typeof value === "string" && value.trim().length > 0) {
      paths.add(value.trim());
    }
  };

  const p = asRecord(input.params);
  const toolCall = asRecord(p.toolCall);
  const locations = Array.isArray(toolCall.locations) ? toolCall.locations : [];
  for (const location of locations) {
    addIfNonEmpty(asRecord(location).path);
  }

  for (const rawSource of [toolCall.rawInput, input.knownRawInput]) {
    const raw = asRecord(rawSource);
    for (const key of PATH_INPUT_KEYS) {
      addIfNonEmpty(raw[key]);
    }
    if (Array.isArray(raw.paths)) {
      for (const candidate of raw.paths) {
        addIfNonEmpty(candidate);
      }
    }
  }
  return [...paths];
};

export type PermissionPolicyMode = "plan" | "specify" | "verify" | "unrestricted";

export interface PhasePermissionDecision {
  readonly allowAutoApprove: boolean;
  /** When true, reject the permission request outright without user prompt. */
  readonly reject?: boolean | undefined;
  readonly warning?: string | undefined;
}

/** The subset of a workspace row the pre-tool-use policy depends on. */
export interface PreToolUseRoleRow {
  readonly kind: WorkspaceKind;
  readonly phase: string;
}

/**
 * Maps a workspace's state onto its pre-tool-use permission policy. The
 * active verify step wins (read-only), then Plan (doc whitelist), then Specify
 * (read-only planning). `onboarding` Missions run in the project root and must
 * edit code, initialize git, and write `.agents/**`, so they stay
 * `unrestricted` like `build` — as do `worker` workspaces, which implement one
 * orchestration task inside their own worktree.
 */
export const resolvePreToolUseRole = (
  row: PreToolUseRoleRow | null,
  activeMissionStep: "verify" | undefined,
): PermissionPolicyMode => {
  if (activeMissionStep === "verify") {
    return "verify";
  }
  if (row?.kind === "plan") {
    return "plan";
  }
  if (row?.kind === "mission") {
    // `onboarding` runs directly in the project root: git init, `AGENTS.md`,
    // `.agents/sakti.json` (or legacy `.agents/scripts.json`) and script
    // verification all need writes.
    if (row.phase === "onboarding") {
      return "unrestricted";
    }
    return row.phase === "specify" ? "specify" : "unrestricted";
  }
  return "unrestricted";
};

/** The shell command a permission frame carries, without the title fallback. */
const commandFromRawInput = (
  toolCall: Record<string, unknown>,
  knownRawInput: unknown,
): string | undefined => {
  const tcRaw = asRecord(toolCall.rawInput);
  if (typeof tcRaw.command === "string") {
    return tcRaw.command;
  }
  const known = asRecord(knownRawInput);
  if (typeof known.command === "string") {
    return known.command;
  }
  return undefined;
};

const commandTextFromPermission = (
  toolCall: Record<string, unknown>,
  knownRawInput: unknown,
  title: string | undefined,
): string => commandFromRawInput(toolCall, knownRawInput) ?? title ?? "";

/**
 * Evaluates a `session/request_permission` call for the workspace's active
 * lifecycle policy (`plan`, `specify`, `verify`, or `unrestricted`).
 */
export const evaluatePhasePermission = (input: {
  readonly policyMode: PermissionPolicyMode;
  readonly projectRoot: string;
  readonly params: unknown;
  readonly toolKind?: string | undefined;
  readonly toolName?: string | undefined;
  readonly title?: string | undefined;
  readonly knownRawInput?: unknown;
  /** Mission slug (`<projectId>:<slug>` → `<slug>`), so Specify can write its own specs. */
  readonly missionSlug?: string | undefined;
  /** Workspace root the harness runs in; enables the `codedb` guard. */
  readonly cwd?: string | undefined;
  /** Whether `codedb mcp` is attached to this workspace right now. */
  readonly codedbActive?: boolean | undefined;
  /** Resolved `codedb` binary used for `outline` index probes. */
  readonly codedbCommand?: string | undefined;
  /** Index probe override, so tests never spawn a real `codedb`. */
  readonly isIndexedFile?: ((cwd: string, targetPath: string) => boolean) | undefined;
}): PhasePermissionDecision => {
  const p = asRecord(input.params);
  const toolCall = asRecord(p.toolCall);
  const kind = (
    typeof toolCall.kind === "string" ? toolCall.kind : (input.toolKind ?? "")
  ).toLowerCase();
  const toolName = (
    typeof toolCall.toolName === "string" ? toolCall.toolName : (input.toolName ?? "")
  ).toLowerCase();
  // The `codedb` guard runs before the unrestricted early return on purpose:
  // redirecting shell searches and built-in search tools to the `codedb` MCP
  // applies to Plan, Specify, Verify, and unrestricted Build / Work Slice
  // turns alike, and is orthogonal to what a phase may write.
  const rawCommand = commandFromRawInput(toolCall, input.knownRawInput);
  const codedbGuard = evaluateCodedbGuard({
    codedbActive: input.codedbActive === true,
    ...(rawCommand === undefined ? {} : { command: rawCommand }),
    ...(input.cwd === undefined ? {} : { cwd: input.cwd }),
    ...(input.codedbCommand === undefined ? {} : { codedbCommand: input.codedbCommand }),
    ...(input.isIndexedFile === undefined ? {} : { isIndexedFile: input.isIndexedFile }),
    kind,
    toolName,
  });
  if (!codedbGuard.allowAutoApprove) {
    return codedbGuard;
  }
  if (input.policyMode === "unrestricted") {
    return { allowAutoApprove: true };
  }

  const isFileMutation =
    FILE_MUTATION_TOOL_KINDS.has(kind) || FILE_MUTATION_TOOL_NAMES.has(toolName);
  const targetPaths = extractTargetPathsFromTool({
    knownRawInput: input.knownRawInput,
    params: input.params,
  });

  if (input.policyMode === "verify") {
    if (isFileMutation) {
      return {
        allowAutoApprove: false,
        reject: true,
        warning:
          "Verify phase is read-only: file edits are disabled so Adversarial Review reports defects instead of modifying code.",
      };
    }
    const commandText = commandTextFromPermission(toolCall, input.knownRawInput, input.title);
    if (isShellExecuteTool(kind, toolName) && MUTATING_SHELL_PATTERN.test(commandText)) {
      return {
        allowAutoApprove: false,
        reject: true,
        warning:
          "Verify phase is read-only: mutating shell/git commands are disabled during Adversarial Review.",
      };
    }
    return { allowAutoApprove: true };
  }

  if (input.policyMode === "specify") {
    if (isFileMutation) {
      const missionSlug = input.missionSlug;
      if (
        missionSlug !== undefined &&
        targetPaths.length > 0 &&
        targetPaths.every((candidate) =>
          isSpecifyEditablePath(candidate, input.projectRoot, missionSlug),
        )
      ) {
        return { allowAutoApprove: true };
      }
      return {
        allowAutoApprove: false,
        warning: `Specify phase guard: only Markdown spec/ticket files inside ${missionSpecDirRelative(missionSlug ?? "<slug>")}/ may be written. Record the implementation handoff with transition_mission({ to: "build", specSummary }); every other repository file stays read-only.`,
      };
    }
    const commandText = commandTextFromPermission(toolCall, input.knownRawInput, input.title);
    if (isShellExecuteTool(kind, toolName) && MUTATING_SHELL_PATTERN.test(commandText)) {
      return {
        allowAutoApprove: false,
        warning: `Specify phase guard: mutating shell commands require confirmation; Specify only writes Markdown specs under ${missionSpecDirRelative(input.missionSlug ?? "<slug>")}/ and leaves the rest of the worktree untouched.`,
      };
    }
    return { allowAutoApprove: true };
  }

  // Plan mode: allow whitelisted onboarding & planning docs; guard everything else.
  if (isFileMutation) {
    if (targetPaths.length === 0) {
      return {
        allowAutoApprove: false,
        warning:
          "Plan workspace whitelist guard: unable to verify target file path against allowed onboarding/doc paths (AGENTS.md, .agents/**, root *.md, docs/**/*.md). Prefer creating a Mission for code changes.",
      };
    }
    const disallowed = targetPaths.filter(
      (candidate) => !isPlanEditablePath(candidate, input.projectRoot),
    );
    if (disallowed.length > 0) {
      return {
        allowAutoApprove: false,
        warning: `Plan workspace whitelist restriction: ${disallowed.join(", ")} is outside editable onboarding/docs paths (AGENTS.md, .agents/**, root *.md, docs/**/*.md). Propose a Mission via create_mission instead.`,
      };
    }
    return { allowAutoApprove: true };
  }

  const commandText = commandTextFromPermission(toolCall, input.knownRawInput, input.title);
  if (isShellExecuteTool(kind, toolName) && MUTATING_SHELL_PATTERN.test(commandText)) {
    return {
      allowAutoApprove: false,
      warning:
        "Plan workspace whitelist guard: mutating shell commands on main require confirmation. Delegate repo edits to a Mission via create_mission.",
    };
  }

  return { allowAutoApprove: true };
};

/** Builds an ACP `session/request_permission` rejection payload. */
export const buildPermissionRejectOutcome = (
  options: readonly {
    readonly optionId?: string | undefined;
    readonly kind?: string | undefined;
  }[],
): {
  readonly outcome:
    | { readonly outcome: "selected"; readonly optionId: string }
    | { readonly outcome: "cancelled" };
} => {
  const rejectOption = options.find(
    (option) =>
      option.kind?.startsWith("reject") === true ||
      option.optionId?.includes("reject") === true ||
      option.optionId?.includes("deny") === true,
  );
  if (rejectOption?.optionId !== undefined) {
    return {
      outcome: {
        optionId: rejectOption.optionId,
        outcome: "selected",
      },
    };
  }
  return { outcome: { outcome: "cancelled" } };
};

/** Backward-compatible Plan-scoped helper wrapper. */
export const evaluatePlanPermission = (input: {
  readonly projectRoot: string;
  readonly params: unknown;
  readonly toolKind?: string | undefined;
  readonly toolName?: string | undefined;
  readonly title?: string | undefined;
  readonly knownRawInput?: unknown;
}): PhasePermissionDecision =>
  evaluatePhasePermission({
    ...input,
    policyMode: "plan",
  });
