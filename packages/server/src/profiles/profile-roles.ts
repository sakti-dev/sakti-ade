import type {
  MissionPhase,
  ProfileRoleConfig,
  ProfileRoleId,
  ProfileRoles,
  WorkspaceKind,
} from "../protocol.ts";

/**
 * Per-role Profile resolution (Ticket 06). Profiles assign
 * `(harnessId, modelId, thinkingLevel)` to the four workspace roles; an unset
 * `specify` inherits `plan`, and `null` model/thinking mean "harness default"
 * (the value the harness reports on `session/new`) instead of a fake label.
 */

const ROLE_IDS: readonly ProfileRoleId[] = [
  "plan",
  "specify",
  "build",
  "review",
];

/** Harness ids the seeds may reference (`vibe-acp` first). */
const DEFAULT_HARNESS_ID = "vibe-acp";
const ANTIGRAVITY_HARNESS_ID = "antigravity";

const role = (
  harnessId: string,
  modelId: string | null = null,
  thinkingLevel: string | null = null
): ProfileRoleConfig => ({ harnessId, modelId, thinkingLevel });

export interface ProfileSeed {
  readonly id: string;
  readonly name: string;
  readonly roles: ProfileRoles;
}

/**
 * Built-in presets. Every model/thinking slot starts at `null` ("Harness
 * default") because a real catalog only exists after a session opens or the
 * user clicks **Refresh Models**; only the harness split differs per preset.
 */
export const DEFAULT_PROFILE_SEEDS: readonly ProfileSeed[] = [
  {
    id: "balanced",
    name: "Balanced",
    roles: {
      plan: role(DEFAULT_HARNESS_ID),
      specify: null,
      build: role(DEFAULT_HARNESS_ID),
      review: role(DEFAULT_HARNESS_ID),
    },
  },
  {
    id: "deep",
    name: "Deep",
    roles: {
      plan: role(DEFAULT_HARNESS_ID),
      specify: null,
      build: role(DEFAULT_HARNESS_ID),
      review: role(ANTIGRAVITY_HARNESS_ID),
    },
  },
  {
    id: "fast",
    name: "Fast",
    roles: {
      plan: role(ANTIGRAVITY_HARNESS_ID),
      specify: null,
      build: role(ANTIGRAVITY_HARNESS_ID),
      review: role(ANTIGRAVITY_HARNESS_ID),
    },
  },
];

export const DEFAULT_PROFILE_ID = "balanced";

/**
 * Role a workspace currently plays, used for Profile resets and handoffs.
 * A `worker` workspace implements one orchestration task with write access, so
 * it takes the Build role config.
 */
export const roleForWorkspace = (input: {
  readonly kind: WorkspaceKind;
  readonly phase: MissionPhase;
}): ProfileRoleId => {
  if (input.kind === "plan") {
    return "plan";
  }
  if (input.kind === "worker") {
    return "build";
  }
  switch (input.phase) {
    case "specify":
      return "specify";
    case "build":
    case "done":
    case "onboarding":
      // An onboarding Mission runs unrestricted in the project root, so it
      // takes the Build role config.
      return "build";
    case "review":
      return "review";
    default:
      return "plan";
  }
};

/** Resolves one role, letting an unset `specify` inherit `plan`. */
export const resolveProfileRole = (
  roles: ProfileRoles,
  roleId: ProfileRoleId
): ProfileRoleConfig =>
  roleId === "specify" ? (roles.specify ?? roles.plan) : roles[roleId];

const asString = (value: unknown): string | null =>
  typeof value === "string" && value.trim().length > 0 ? value.trim() : null;

const parseRole = (raw: unknown): ProfileRoleConfig | null => {
  if (typeof raw !== "object" || raw === null) {
    return null;
  }
  const entry = raw as Record<string, unknown>;
  const harnessId = asString(entry.harnessId);
  if (harnessId === null) {
    return null;
  }
  return {
    harnessId,
    modelId: asString(entry.modelId),
    thinkingLevel: asString(entry.thinkingLevel),
  };
};

/**
 * Defensive decode of a persisted `roles_json` payload. A missing role falls
 * back to the Profile's `plan` config so a hand-edited row can never strand a
 * workspace without a harness.
 */
export const normalizeProfileRoles = (raw: unknown): ProfileRoles => {
  const entry =
    typeof raw === "object" && raw !== null
      ? (raw as Record<string, unknown>)
      : {};
  const plan = parseRole(entry["plan"]) ?? role(DEFAULT_HARNESS_ID);
  const specify = parseRole(entry["specify"]);
  const build = parseRole(entry["build"]) ?? plan;
  const review = parseRole(entry["review"]) ?? plan;
  return { plan, specify, build, review };
};

/** True when `value` is one of the four role ids. */
export const isProfileRoleId = (value: unknown): value is ProfileRoleId =>
  typeof value === "string" &&
  ROLE_IDS.some((candidate) => candidate === value);
