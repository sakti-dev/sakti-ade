import type { HarnessCompatibilityVerdict } from "./harness-contracts.ts";

/**
 * Structured ACP harness compatibility rules: a curated whitelist of verified
 * ACP Registry agents (mapping registry agent ids onto Sakti dialects) and a
 * blocklist of known-broken harness signatures (stderr patterns, unsupported
 * protocol versions, per-agent broken versions).
 */

/**
 * A curated, verified ACP Registry agent. `aliases` also match harness ids
 * used inside Sakti (e.g. the builtin `vibe-acp` harness) so whitelist lookups
 * work from either side.
 */
export interface VerifiedRegistryAgentSpec {
  readonly registryAgentId: string;
  readonly aliases: readonly string[];
  /** Sakti ACP dialect this agent speaks (`vibe-acp` / `antigravity`). */
  readonly dialectId: string;
  readonly label: string;
  /** Lowest agent version known to work over ACP. */
  readonly minAgentVersion?: string | undefined;
  /** Exact agent versions with known-broken ACP behavior. */
  readonly brokenVersions?: readonly string[] | undefined;
}

/**
 * Curated **Verified (Whitelist)** ACP Registry agents. Ids mirror the
 * published `registry.json` entries; aliases cover the spellings users and
 * older registry snapshots use.
 */
export const VERIFIED_ACP_REGISTRY_AGENTS: readonly VerifiedRegistryAgentSpec[] =
  [
    {
      aliases: ["vibe-acp", "mistral-vibe-acp"],
      dialectId: "vibe-acp",
      label: "Mistral Vibe",
      registryAgentId: "mistral-vibe",
    },
    {
      aliases: ["claude-acp", "claude-agent-acp", "claude-code-acp"],
      dialectId: "vibe-acp",
      label: "Claude Agent",
      registryAgentId: "claude-agent-acp",
    },
    {
      aliases: ["codex", "codex-acp", "openai-codex-acp"],
      dialectId: "vibe-acp",
      label: "Codex",
      registryAgentId: "codex-acp",
    },
    {
      aliases: ["opencode-v2", "opencode-acp"],
      dialectId: "vibe-acp",
      label: "OpenCode",
      registryAgentId: "opencode",
    },
    {
      aliases: ["kimi", "kimi-cli", "kimi-code"],
      dialectId: "vibe-acp",
      label: "Kimi CLI",
      registryAgentId: "kimi-cli",
    },
    {
      // `agy acp >= 1.5.5` is the first ACP-resilient release (ADR 0003).
      aliases: ["antigravity", "agy", "google-antigravity"],
      dialectId: "antigravity",
      label: "Google Antigravity",
      minAgentVersion: "1.5.5",
      registryAgentId: "antigravity-acp",
    },
  ];

const verifiedByAgentId = new Map<string, VerifiedRegistryAgentSpec>();
for (const spec of VERIFIED_ACP_REGISTRY_AGENTS) {
  verifiedByAgentId.set(spec.registryAgentId, spec);
  for (const alias of spec.aliases) {
    if (!verifiedByAgentId.has(alias)) {
      verifiedByAgentId.set(alias, spec);
    }
  }
}

/** Whitelist lookup for a registry agent id or one of its Sakti aliases. */
export const verifiedRegistryAgent = (
  agentId: string | null | undefined
): VerifiedRegistryAgentSpec | null =>
  agentId === null || agentId === undefined || agentId.length === 0
    ? null
    : (verifiedByAgentId.get(agentId) ?? null);

/** True for a curated verified registry agent id or alias. */
export const isVerifiedRegistryAgent = (
  agentId: string | null | undefined
): boolean => verifiedRegistryAgent(agentId) !== null;

/**
 * Canonical ACP Registry agent id for a harness/agent id, resolving Sakti
 * aliases (e.g. `vibe-acp` -> `mistral-vibe`); unknown ids pass through so
 * custom registry agents still resolve against the live registry.
 */
export const resolveRegistryAgentId = (
  harnessId: string | null | undefined
): string =>
  verifiedRegistryAgent(harnessId)?.registryAgentId ?? harnessId ?? "";

/**
 * Known-issues **Blocklist**: stderr signatures of broken runtimes and
 * wrappers. A candidate emitting one of these is rejected outright (with
 * `blocked: true`) instead of failing a generic preflight.
 */
export interface BlockedStderrRule {
  readonly pattern: RegExp;
  readonly reason: string;
}

export const BLOCKED_STDERR_RULES: readonly BlockedStderrRule[] = [
  {
    // Stale Nix/store or bundled runtimes (the classic T3 LD_LIBRARY_PATH
    // breakage) surface as a missing C++ runtime symbol version.
    pattern: /GLIBCXX_[\d.]+[\s\S]*not found/iu,
    reason: "broken runtime: missing GLIBCXX C++ library",
  },
  {
    pattern: /No module named [^\s]+/iu,
    reason: "broken install: missing Python module",
  },
  {
    pattern: /ENOEXEC/iu,
    reason: "executable format error (ENOEXEC)",
  },
  {
    // ACP wraps a CLI that was built without the `acp`/server subcommand.
    pattern: /does not include[\s\S]*server/iu,
    reason: "build does not include the ACP server",
  },
  {
    pattern: /unknown subcommand/iu,
    reason: "unknown subcommand (version too old for ACP)",
  },
  {
    pattern: /SyntaxError/iu,
    reason: "broken wrapper script (SyntaxError)",
  },
];

export const blockedStderrReason = (
  stderr: string | null | undefined
): string | null => {
  if (stderr === null || stderr === undefined || stderr.length === 0) {
    return null;
  }
  for (const rule of BLOCKED_STDERR_RULES) {
    if (rule.pattern.test(stderr)) {
      return rule.reason;
    }
  }
  return null;
};

const parseVersionParts = (version: string): readonly number[] =>
  version
    .split(".")
    .map((part) => Math.trunc(Number(/^\d+/u.exec(part)?.[0] ?? 0)));

/**
 * Compares dotted numeric versions (`1.5.5` vs `1.10.0`); non-numeric tails
 * (`1.5.5-beta`) compare by their numeric prefix only. Returns `< 0` when
 * `left` is older, `0` when equal, `> 0` when newer.
 */
export const compareVersions = (left: string, right: string): number => {
  const leftParts = parseVersionParts(left);
  const rightParts = parseVersionParts(right);
  const length = Math.max(leftParts.length, rightParts.length);
  for (let index = 0; index < length; index += 1) {
    const delta = (leftParts[index] ?? 0) - (rightParts[index] ?? 0);
    if (delta !== 0) {
      return delta;
    }
  }
  return 0;
};

/** True when `version` is strictly below `minimum`. */
export const isVersionBelow = (version: string, minimum: string): boolean =>
  compareVersions(version, minimum) < 0;

/** Input accepted by `checkCompatibility`. */
export interface HarnessCompatibilityInput {
  /** Harness id or registry agent id (aliases resolve to the whitelist). */
  readonly harnessId: string;
  /** ACP protocol version the agent answered with; must be `1` when present. */
  readonly protocolVersion?: number | null | undefined;
  /** Agent version reported by `initialize.agentInfo.version`. */
  readonly agentVersion?: string | null | undefined;
  /** Captured stderr of the spawn/probe. */
  readonly stderr?: string | null | undefined;
  /** Agent capabilities reported by `initialize`. */
  readonly capabilities?: Readonly<Record<string, unknown>> | null | undefined;
}

/**
 * Structured compatibility verdict for one harness candidate: blocks
 * known-broken stderr signatures, unsupported `protocolVersion`s, and
 * per-agent known-broken versions, with a human-readable `reason`.
 */
export const checkCompatibility = (
  input: HarnessCompatibilityInput
): HarnessCompatibilityVerdict => {
  const stderrReason = blockedStderrReason(input.stderr);
  if (stderrReason !== null) {
    return { blocked: true, ok: false, reason: stderrReason };
  }
  if (
    input.protocolVersion !== undefined &&
    input.protocolVersion !== null &&
    input.protocolVersion !== 1
  ) {
    return {
      blocked: true,
      ok: false,
      reason: `unsupported ACP protocol version ${input.protocolVersion} (expected 1)`,
    };
  }
  const verified = verifiedRegistryAgent(input.harnessId);
  if (
    verified !== null &&
    input.agentVersion !== undefined &&
    input.agentVersion !== null &&
    input.agentVersion.length > 0
  ) {
    const broken =
      verified.brokenVersions?.some(
        (version) => compareVersions(version, input.agentVersion ?? "") === 0
      ) ?? false;
    if (broken) {
      return {
        blocked: true,
        ok: false,
        reason: `${verified.label} ${input.agentVersion} has a known ACP bug; upgrade required`,
      };
    }
    if (
      verified.minAgentVersion !== undefined &&
      isVersionBelow(input.agentVersion, verified.minAgentVersion)
    ) {
      return {
        blocked: true,
        ok: false,
        reason: `${verified.label} ${input.agentVersion} is too old for ACP (needs >= ${verified.minAgentVersion})`,
      };
    }
  }
  return { blocked: false, ok: true };
};
