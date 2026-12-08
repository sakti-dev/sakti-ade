import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { composedCodedbPath } from "../codedb/codedb-bundle.ts";
import type {
  HarnessActiveSource,
  HarnessAvailabilityDto,
  HarnessSkippedCandidateDto,
  HarnessVerifyResultDto,
  PermissionMode,
} from "../protocol.ts";
import type { AcpDialect, AcpHarnessId } from "./acp-dialect.ts";
import {
  ACP_HARNESS_IDS,
  dialectForHarnessId,
  isAcpHarnessId,
} from "./acp-dialect.ts";
import type {
  HarnessInstaller,
  HarnessPreflightResult,
  ManagedInstallStatus,
  RegisteredProviderSpec,
} from "./harness-contracts.ts";
import {
  runHarnessPreflight,
  verifyHarnessConnection,
} from "./harness-preflight.ts";
import type { HarnessLaunchSpec } from "./launch-spec.ts";
import {
  isHarnessScriptPath,
  resolveHarnessLaunchSpec,
} from "./launch-spec.ts";

/**
 * Harness registry: replaces the hardcoded `vibe-acp` launch with a registry
 * of ACP harnesses — the builtins (`vibe-acp`, Antigravity `agy acp`), plus
 * registered providers (registry/custom) and app-managed installs — with
 * multi-candidate binary resolution (`override` -> host paths -> managed),
 * `initialize` preflight with compatibility rules, skipped-candidate
 * tracking, and the environment scrubbing Antigravity needs to reach the
 * host keyring.
 */

export type HarnessEnvironment = Readonly<Record<string, string>>;

export interface HarnessProbeResult {
  readonly ok: boolean;
  readonly reason?: string | undefined;
}

export type HarnessProbe = (spec: HarnessLaunchSpec) => HarnessProbeResult;

/** Full preflight verdict for one candidate (compat-aware `initialize`). */
export type HarnessPreflightProbe = (
  spec: HarnessLaunchSpec,
  harnessId: string
) => HarnessPreflightResult;

export interface HarnessDescriptor {
  readonly id: AcpHarnessId;
  readonly label: string;
  readonly dialect: AcpDialect;
  /** Binary name resolved through the candidate list. */
  readonly binary: string;
  /** Human-facing command line (`vibe-acp`, `agy acp --disable-telemetry`). */
  readonly displayCommand: string;
  /** Args every launch of this harness gets (e.g. `acp --disable-telemetry`). */
  readonly baseArgs: readonly string[];
  /** Ordered candidate executables (absolute paths, or the test script). */
  readonly candidates: readonly string[];
  /** `agy acp` accepts `--dangerously-skip-permissions`. */
  readonly supportsSkipPermissions: boolean;
  readonly scrubEnvironment?:
    | ((environment: HarnessEnvironment) => HarnessEnvironment)
    | undefined;
}

export interface HarnessLaunchRequest {
  readonly harnessId?: string | null | undefined;
  readonly permissionMode?: PermissionMode | undefined;
}

export interface HarnessResolvedLaunch {
  readonly harnessId: AcpHarnessId;
  readonly label: string;
  readonly dialect: AcpDialect;
  readonly spec: HarnessLaunchSpec;
  readonly binaryPath: string | null;
  /** True when the subprocess was spawned with the permission bypass flag. */
  readonly skippedPermissions: boolean;
  /** Why the candidate could not be preflighted (launch is still attempted). */
  readonly unavailableReason?: string | undefined;
}

/** One candidate that failed preflight or hit the compatibility blocklist. */
export interface HarnessCandidateResolution {
  readonly binaryPath: string;
  readonly ok: boolean;
  readonly reason?: string | undefined;
  readonly blocked: boolean;
  readonly activeSource: HarnessActiveSource | null;
  readonly detectedVersion: string | null;
  readonly protocolVersion?: number | undefined;
  readonly skippedCandidates: readonly HarnessSkippedCandidateDto[];
}

export interface HarnessRegistry {
  readonly defaultHarnessId: AcpHarnessId;
  /** True when a `.ts`/`.js`/`.mjs` script stands in for real binaries. */
  readonly scriptMode: boolean;
  readonly ids: readonly AcpHarnessId[];
  /** Coerces any persisted/unknown id onto a registered harness. */
  readonly normalize: (harnessId: string | null | undefined) => AcpHarnessId;
  readonly descriptor: (
    harnessId: string | null | undefined
  ) => HarnessDescriptor;
  readonly dialect: (harnessId: string | null | undefined) => AcpDialect;
  readonly launch: (request: HarnessLaunchRequest) => HarnessResolvedLaunch;
  readonly availability: () => readonly HarnessAvailabilityDto[];
  /**
   * Replaces the per-harness binary overrides (Settings `PUT
   * /harnesses/:id/binary-path`) and re-resolves candidates, dropping cached
   * `initialize` probes so the next launch re-probes the new path.
   */
  readonly refreshBinaryOverrides: (
    overrides: Partial<Record<AcpHarnessId, string>>
  ) => void;
  readonly refreshRegisteredProviders?: (
    providers: readonly RegisteredProviderSpec[]
  ) => void;
  readonly refreshManagedInstalls?: () => void;
  readonly verify?: (harnessId: string) => HarnessVerifyResultDto;
}

/**
 * Generous but bounded: a cold `uv`/Python `vibe-acp` start can take a few
 * seconds, while a broken candidate must not stall harness resolution.
 */
const PROBE_TIMEOUT_MS = 8000;

const CRASHPAD_ENV_PATTERN = /CRASHPAD/iu;
const GOOGLE_ENV_PATTERN = /^GOOGLE_/u;
const AGY_ACP_ENV_PATTERN = /^AGY_ACP_/u;

/**
 * Google credentials that break `agy`'s host keyring auth when they are set
 * but unconfigured (the CLI prefers the env var over `~/.gemini` and then
 * fails to authenticate).
 */
const SCRUBBED_ANTIGRAVITY_KEYS = new Set([
  "GEMINI_API_KEY",
  "GCLOUD_PROJECT",
  "CLOUDSDK_CORE_PROJECT",
]);

/**
 * Strips the environment that breaks `agy acp` inside Electron: inherited
 * Crashpad pipe handles (the CLI aborts attaching to the editor's crash
 * reporter), unconfigured Google/Gemini project vars (they shadow the host
 * `~/.gemini` credentials), and stale `AGY_ACP_*` overrides. Auto-update is
 * disabled because a mid-session CLI swap kills loaded sessions.
 */
export const scrubAntigravityAcpEnvironment = (
  environment: HarnessEnvironment
): HarnessEnvironment => {
  const scrubbed: Record<string, string> = {};
  for (const [key, value] of Object.entries(environment)) {
    if (
      CRASHPAD_ENV_PATTERN.test(key) ||
      GOOGLE_ENV_PATTERN.test(key) ||
      AGY_ACP_ENV_PATTERN.test(key) ||
      SCRUBBED_ANTIGRAVITY_KEYS.has(key)
    ) {
      continue;
    }
    scrubbed[key] = value;
  }
  scrubbed["AGY_CLI_DISABLE_AUTO_UPDATE"] = "true";
  return scrubbed;
};

/** Parent environment reduced to defined string values. */
export const toHarnessEnvironment = (
  environment: NodeJS.ProcessEnv | HarnessEnvironment
): HarnessEnvironment => {
  const result: Record<string, string> = {};
  for (const [key, value] of Object.entries(environment)) {
    if (typeof value === "string") {
      result[key] = value;
    }
  }
  return result;
};

const isExecutableFile = (candidate: string): boolean => {
  try {
    const real = fs.realpathSync(candidate);
    const stat = fs.statSync(real);
    if (!stat.isFile()) {
      return false;
    }
    fs.accessSync(real, fs.constants.X_OK);
    return true;
  } catch {
    return false;
  }
};

/**
 * Candidate executables for one binary, best first: a user-configured
 * override wins outright, then `~/.local/bin` (uv/pipx) and
 * `~/.nix-profile/bin` (a GUI-launched Electron app inherits a minimal
 * `PATH`), then the `PATH` entries, then the app-managed install, and
 * finally the bare name (the spawner resolves it for tests/package
 * managers).
 */
export const harnessBinaryCandidates = (
  binary: string,
  options: {
    readonly override?: string | undefined;
    readonly environment?: HarnessEnvironment | undefined;
    readonly homeDir?: string | undefined;
    readonly managedPath?: string | undefined;
  } = {}
): readonly string[] => {
  const candidates: string[] = [];
  const push = (candidate: string | undefined): void => {
    if (
      candidate !== undefined &&
      candidate.length > 0 &&
      !candidates.includes(candidate)
    ) {
      candidates.push(candidate);
    }
  };
  push(options.override);
  if (path.isAbsolute(binary)) {
    push(binary);
    return candidates;
  }
  const home = options.homeDir ?? os.homedir();
  push(path.join(home, ".local", "bin", binary));
  push(path.join(home, ".nix-profile", "bin", binary));
  const environment = options.environment ?? toHarnessEnvironment(process.env);
  const pathEntries = (environment["PATH"] ?? "")
    .split(path.delimiter)
    .filter((entry) => entry.length > 0);
  for (const entry of pathEntries) {
    push(path.join(entry, binary));
  }
  // App-managed install (managed ACP installer) before the bare-name
  // last resort, so a broken PATH entry falls through to it.
  push(options.managedPath);
  // Last resort: let the spawner resolve a bare name (tests, package managers).
  push(binary);
  return candidates;
};

const INITIALIZE_FRAME = JSON.stringify({
  id: 1,
  jsonrpc: "2.0",
  method: "initialize",
  params: {
    clientInfo: { name: "sakti-code", version: "0.1.0" },
    protocolVersion: 1,
  },
});

/**
 * Legacy default preflight: spawn the candidate and require a real
 * `initialize` response, so a broken PATH entry (stale Nix store build,
 * wrapper that exits) never wins over a working binary further down the
 * list. New code paths use `runHarnessPreflight` (compat-aware).
 */
export const probeHarnessInitialize: HarnessProbe = (spec) => {
  try {
    const result = spawnSync(spec.command, [...spec.args], {
      encoding: "utf-8",
      env: spec.env === undefined ? process.env : { ...spec.env },
      input: `${INITIALIZE_FRAME}\n`,
      timeout: PROBE_TIMEOUT_MS,
    });
    if (result.error !== undefined && result.error !== null) {
      return { ok: false, reason: result.error.message };
    }
    for (const line of (result.stdout ?? "").split("\n")) {
      const trimmed = line.trim();
      if (trimmed.length === 0) {
        continue;
      }
      let frame: {
        readonly id?: unknown;
        readonly error?: { readonly message?: string };
      };
      try {
        frame = JSON.parse(trimmed) as typeof frame;
      } catch {
        continue;
      }
      if (frame.id !== 1) {
        continue;
      }
      return frame.error === undefined
        ? { ok: true }
        : { ok: false, reason: frame.error.message ?? "initialize failed" };
    }
    const stderrLines = (result.stderr ?? "")
      .split("\n")
      .map((line) => line.trim())
      .filter((line) => line.length > 0);
    return {
      ok: false,
      reason:
        stderrLines.length > 0
          ? stderrLines.slice(-2).join(" | ")
          : "no initialize response",
    };
  } catch (error) {
    return {
      ok: false,
      reason: error instanceof Error ? error.message : "probe failed",
    };
  }
};

const AUTH_REASON_PATTERN = /authenticat|sign in|not signed in|unauthoriz/iu;

export interface CreateHarnessRegistryOptions {
  /**
   * A `.ts`/`.js`/`.mjs` harness script stands in for both harnesses (tests,
   * custom harnesses): the current Node runtime executes it and the dialect is
   * still selectable per workspace.
   */
  readonly harnessScriptPath?: string | undefined;
  /** Per-harness binary overrides (Settings / SQLite `binary_path`). */
  readonly binaryOverrides?: Partial<Record<AcpHarnessId, string>> | undefined;
  readonly environment?: HarnessEnvironment | undefined;
  readonly homeDir?: string | undefined;
  /** Injectable `initialize` preflight; defaults to a real spawn. */
  readonly probe?: HarnessProbe | undefined;
  /** Injectable compat-aware preflight (wins over `probe`). */
  readonly preflight?: HarnessPreflightProbe | undefined;
  readonly defaultHarnessId?: AcpHarnessId | undefined;
  /** Registered providers (registry/custom) resolved alongside builtins. */
  readonly registeredProviders?: readonly RegisteredProviderSpec[] | undefined;
  /** Managed installer providing app-managed binary candidates. */
  readonly installer?: HarnessInstaller | undefined;
}

const antigravityArgs = ["acp", "--disable-telemetry"] as const;
/**
 * Mutable per-registry state shared by the module-level helpers, so the
 * factory stays thin wiring and each resolution step is testable in
 * isolation.
 */
interface HarnessRegistryState {
  readonly environment: HarnessEnvironment;
  readonly scriptPath: string | undefined;
  readonly scriptMode: boolean;
  readonly homeDir: string | undefined;
  readonly installer: HarnessInstaller | undefined;
  readonly preflight: HarnessPreflightProbe;
  readonly defaultHarnessId: AcpHarnessId;
  /** User binary overrides; refreshed from Settings without rebuilding. */
  binaryOverrides: Partial<Record<AcpHarnessId, string>>;
  /** Registered providers (registry/custom); refreshed from the hub. */
  providers: readonly RegisteredProviderSpec[];
  readonly providersById: Map<string, RegisteredProviderSpec>;
  descriptors: Map<AcpHarnessId, HarnessDescriptor>;
  /** Cached preflight verdicts per harness id. */
  readonly probes: Map<AcpHarnessId, HarnessCandidateResolution>;
}

const managedPathFor = (
  state: HarnessRegistryState,
  harnessId: string
): string | undefined => {
  const managed = state.installer?.getManagedBinaryPath(harnessId);
  return managed === null || managed === undefined ? undefined : managed;
};

const builtinDescriptor = (
  state: HarnessRegistryState,
  harnessId: AcpHarnessId
): HarnessDescriptor => {
  const dialect = dialectForHarnessId(harnessId);
  const binary = harnessId === "vibe-acp" ? "vibe-acp" : "agy";
  const displayCommand =
    harnessId === "vibe-acp" ? binary : [binary, ...antigravityArgs].join(" ");
  if (state.scriptMode) {
    return {
      baseArgs: [],
      binary,
      candidates: [state.scriptPath as string],
      dialect,
      displayCommand,
      id: harnessId,
      label: dialect.label,
      // The flag reaches the mock process argv so tests can assert the
      // conditional `--dangerously-skip-permissions` spawn exactly.
      supportsSkipPermissions: harnessId === "antigravity",
    };
  }
  const candidates = harnessBinaryCandidates(binary, {
    environment: state.environment,
    ...(state.binaryOverrides[harnessId] === undefined
      ? {}
      : { override: state.binaryOverrides[harnessId] }),
    ...(managedPathFor(state, harnessId) === undefined
      ? {}
      : { managedPath: managedPathFor(state, harnessId) }),
    ...(state.homeDir === undefined ? {} : { homeDir: state.homeDir }),
  });
  if (harnessId === "vibe-acp") {
    return {
      baseArgs: [],
      binary,
      candidates,
      dialect,
      displayCommand,
      id: harnessId,
      label: dialect.label,
      supportsSkipPermissions: false,
    };
  }
  return {
    baseArgs: [...antigravityArgs],
    binary,
    candidates,
    dialect,
    displayCommand,
    id: harnessId,
    label: dialect.label,
    scrubEnvironment: scrubAntigravityAcpEnvironment,
    supportsSkipPermissions: true,
  };
};

/** Registered (registry/custom) providers keep their own command line. */
const providerDescriptor = (
  state: HarnessRegistryState,
  spec: RegisteredProviderSpec
): HarnessDescriptor => ({
  baseArgs: [...spec.args],
  binary: spec.command,
  candidates: harnessBinaryCandidates(spec.command, {
    environment: state.environment,
    ...(state.binaryOverrides[spec.id] === undefined
      ? {}
      : { override: state.binaryOverrides[spec.id] }),
    ...(managedPathFor(state, spec.id) === undefined
      ? {}
      : { managedPath: managedPathFor(state, spec.id) }),
    ...(state.homeDir === undefined ? {} : { homeDir: state.homeDir }),
  }),
  dialect: dialectForHarnessId(spec.dialectId),
  displayCommand:
    spec.args.length > 0
      ? [spec.command, ...spec.args].join(" ")
      : spec.command,
  id: spec.id,
  label: spec.label,
  ...(spec.dialectId === "antigravity"
    ? { scrubEnvironment: scrubAntigravityAcpEnvironment }
    : {}),
  supportsSkipPermissions: false,
});

const buildDescriptors = (
  state: HarnessRegistryState
): Map<AcpHarnessId, HarnessDescriptor> => {
  const descriptors = new Map<AcpHarnessId, HarnessDescriptor>();
  for (const id of ACP_HARNESS_IDS) {
    descriptors.set(id, builtinDescriptor(state, id));
  }
  for (const spec of state.providers) {
    // Builtins keep their curated descriptor; provider specs with a
    // builtin id only contribute metadata (source/verified/installable).
    if (!isAcpHarnessId(spec.id)) {
      descriptors.set(spec.id, providerDescriptor(state, spec));
    }
  }
  return descriptors;
};

const normalizeHarnessId = (
  state: HarnessRegistryState,
  harnessId: string | null | undefined
): AcpHarnessId => {
  if (isAcpHarnessId(harnessId)) {
    return harnessId;
  }
  if (
    harnessId !== null &&
    harnessId !== undefined &&
    state.providersById.has(harnessId)
  ) {
    return harnessId;
  }
  return state.defaultHarnessId;
};

const descriptorFor = (
  state: HarnessRegistryState,
  harnessId: string | null | undefined
): HarnessDescriptor =>
  state.descriptors.get(normalizeHarnessId(state, harnessId)) ??
  (state.descriptors.get(state.defaultHarnessId) as HarnessDescriptor);

/**
 * Environment a harness subprocess is spawned with: the dialect's own scrub
 * (Antigravity needs the host keyring) plus the managed `codedb` directory
 * appended **last** on `PATH`, so a `codedb` the user installed themselves
 * still wins.
 */
const harnessEnvironment = (
  state: HarnessRegistryState,
  current: HarnessDescriptor
): HarnessEnvironment => {
  const base =
    current.scrubEnvironment === undefined
      ? state.environment
      : current.scrubEnvironment(state.environment);
  const pathEntry = base["PATH"];
  if (pathEntry === undefined) {
    return base;
  }
  return {
    ...base,
    PATH: composedCodedbPath(pathEntry, { homeDir: state.homeDir }),
  };
};

const specForHarness = (
  state: HarnessRegistryState,
  current: HarnessDescriptor,
  launchOptions: {
    readonly skippedPermissions: boolean;
    readonly binaryPath?: string | undefined;
  }
): HarnessLaunchSpec => {
  const binaryPath =
    launchOptions.binaryPath ?? (current.candidates[0] as string);
  // Registry `npx`/`uvx` providers record `[package]` as runner args; the
  // managed install already resolves to the standalone package binary itself.
  const effectiveBaseArgs =
    !state.scriptMode &&
    (current.binary === "npx" || current.binary === "uvx") &&
    activeSourceFor(state, current, binaryPath) === "managed"
      ? []
      : current.baseArgs;
  const args = [
    ...effectiveBaseArgs,
    ...(launchOptions.skippedPermissions && current.supportsSkipPermissions
      ? ["--dangerously-skip-permissions"]
      : []),
  ];
  const environment = harnessEnvironment(state, current);
  if (state.scriptMode) {
    return resolveHarnessLaunchSpec(binaryPath, {
      args,
      env: {
        ...environment,
        ...(current.id === "antigravity"
          ? { SAKTI_MOCK_HARNESS: "antigravity" }
          : {}),
      },
    });
  }
  return resolveHarnessLaunchSpec(binaryPath, { args, env: environment });
};

const activeSourceFor = (
  state: HarnessRegistryState,
  current: HarnessDescriptor,
  candidate: string
): HarnessActiveSource => {
  const override = state.binaryOverrides[current.id];
  if (override !== undefined && candidate === override) {
    return "override";
  }
  const managed = managedPathFor(state, current.id);
  if (managed !== undefined && candidate === managed) {
    return "managed";
  }
  return "path";
};

/** Probes one candidate; `null` when it is not an existing executable. */
const probeExistingCandidate = (
  state: HarnessRegistryState,
  current: HarnessDescriptor,
  candidate: string
): HarnessPreflightResult | null => {
  const exists = state.scriptMode
    ? fs.existsSync(candidate)
    : isExecutableFile(candidate);
  if (!exists) {
    return null;
  }
  return state.preflight(
    specForHarness(state, current, {
      binaryPath: candidate,
      skippedPermissions: false,
    }),
    current.id
  );
};

/** Cache bookkeeping for a resolved candidate (skipped unless fresh). */
const rememberResolution = (
  state: HarnessRegistryState,
  current: HarnessDescriptor,
  resolution: HarnessCandidateResolution,
  fresh: boolean
): HarnessCandidateResolution => {
  if (!fresh) {
    state.probes.set(current.id, resolution);
  }
  return resolution;
};

/** The winning resolution for a candidate that answered `initialize`. */
const passingResolution = (
  state: HarnessRegistryState,
  current: HarnessDescriptor,
  candidate: string,
  result: HarnessPreflightResult,
  skippedCandidates: HarnessSkippedCandidateDto[],
  fresh: boolean
): HarnessCandidateResolution =>
  rememberResolution(
    state,
    current,
    {
      activeSource: activeSourceFor(state, current, candidate),
      binaryPath: candidate,
      blocked: false,
      detectedVersion: result.detectedVersion ?? null,
      ok: true,
      protocolVersion: result.protocolVersion,
      skippedCandidates,
    },
    fresh
  );

/**
 * The fallback resolution when every candidate failed: the first existing
 * one is still returned so the spawn error reaches the user instead of
 * being swallowed by the registry.
 */
const failingResolution = (
  state: HarnessRegistryState,
  current: HarnessDescriptor,
  firstExisting: string | null,
  lastReason: string,
  lastBlocked: boolean,
  skippedCandidates: HarnessSkippedCandidateDto[],
  fresh: boolean
): HarnessCandidateResolution =>
  rememberResolution(
    state,
    current,
    {
      activeSource:
        firstExisting === null
          ? null
          : activeSourceFor(state, current, firstExisting),
      binaryPath: firstExisting ?? current.binary,
      blocked: lastBlocked,
      detectedVersion: null,
      ok: false,
      reason: lastReason,
      skippedCandidates,
    },
    fresh
  );

/**
 * First candidate that answers `initialize` (and passes the compatibility
 * rules); every failing or blocked candidate is recorded in
 * `skippedCandidates` so a broken PATH entry cleanly falls through to a
 * working app-managed install.
 */
const resolveCandidate = (
  state: HarnessRegistryState,
  current: HarnessDescriptor,
  fresh = false
): HarnessCandidateResolution => {
  const cached = state.probes.get(current.id);
  if (cached !== undefined && !fresh) {
    return cached;
  }
  let firstExisting: string | null = null;
  let lastReason = `no executable found for ${current.binary}`;
  let lastBlocked = false;
  const skippedCandidates: HarnessSkippedCandidateDto[] = [];
  for (const candidate of current.candidates) {
    const result = probeExistingCandidate(state, current, candidate);
    if (result === null) {
      continue;
    }
    firstExisting ??= candidate;
    if (result.ok) {
      return passingResolution(
        state,
        current,
        candidate,
        result,
        skippedCandidates,
        fresh
      );
    }
    lastReason = result.reason ?? lastReason;
    lastBlocked = result.blocked;
    skippedCandidates.push({
      blocked: result.blocked ? true : undefined,
      path: candidate,
      reason: result.reason ?? "preflight failed",
    });
  }
  return failingResolution(
    state,
    current,
    firstExisting,
    lastReason,
    lastBlocked,
    skippedCandidates,
    fresh
  );
};

/**
 * Unavailability reason with the auth failure mapped onto the dialect's
 * actionable sign-in hint.
 */
const availabilityReason = (
  resolved: HarnessCandidateResolution,
  dialect: AcpDialect
): { readonly reason?: string; readonly signInRequired: boolean } => {
  if (resolved.ok) {
    return { signInRequired: false };
  }
  const raw = resolved.reason ?? "harness unavailable";
  const signInRequired = AUTH_REASON_PATTERN.test(raw);
  return {
    reason: signInRequired ? (dialect.unauthenticated?.message ?? raw) : raw,
    signInRequired,
  };
};

const availabilityEntry = (
  state: HarnessRegistryState,
  id: AcpHarnessId
): HarnessAvailabilityDto => {
  const current = state.descriptors.get(id) as HarnessDescriptor;
  const provider = state.providersById.get(id);
  const resolved = resolveCandidate(state, current);
  const managed: ManagedInstallStatus = state.installer?.getManagedStatus(
    id
  ) ?? {
    harnessId: id,
    installError: null,
    installState: "not_applicable",
    installable: provider?.installable ?? false,
    managedBinaryPath: null,
    managedVersion: null,
  };
  const installable =
    provider?.installable ?? (managed.installable || id === "vibe-acp");
  const installState =
    installable && managed.installState === "not_applicable"
      ? "not_installed"
      : managed.installState;
  const { reason, signInRequired } = availabilityReason(
    resolved,
    current.dialect
  );
  return {
    available: resolved.ok,
    binaryPath: resolved.ok ? resolved.binaryPath : null,
    command: current.displayCommand,
    // Availability is registry-only; the hub merges the cached catalog.
    configOptions: [],
    id: current.id,
    label: current.label,
    promptSteers: current.dialect.promptSteers,
    signInRequired,
    activeSource: resolved.activeSource,
    binaryPathOverride: state.binaryOverrides[id] ?? null,
    detectedVersion: resolved.detectedVersion,
    installError: managed.installError ?? null,
    installState,
    installable,
    managedBinaryPath: managed.managedBinaryPath ?? null,
    managedVersion: managed.managedVersion ?? null,
    skippedCandidates: resolved.skippedCandidates,
    source: provider?.source ?? "builtin",
    verified: provider?.verified ?? true,
    ...(reason === undefined ? {} : { reason }),
  };
};

/** All harness ids, builtins first, without duplicates. */
const allHarnessIds = (state: HarnessRegistryState): readonly AcpHarnessId[] =>
  [...ACP_HARNESS_IDS, ...state.providers.map((spec) => spec.id)].filter(
    (id, index, all) => all.indexOf(id) === index
  );

/**
 * **Verify Connection**: resolves the harness fresh (no probe cache) and
 * runs the deep `initialize` + ephemeral `session/new` round-trip on the
 * winning candidate, reporting every skipped candidate along the way.
 */
const verifyHarness = (
  state: HarnessRegistryState,
  harnessId: string
): HarnessVerifyResultDto => {
  const current = descriptorFor(state, harnessId);
  const resolved = resolveCandidate(state, current, true);
  const base = {
    activeSource: resolved.activeSource,
    binaryPath: resolved.binaryPath,
    harnessId: current.id,
    skippedCandidates: resolved.skippedCandidates,
  };
  const exists = state.scriptMode
    ? fs.existsSync(resolved.binaryPath)
    : isExecutableFile(resolved.binaryPath);
  if (!exists) {
    return {
      ...base,
      detectedVersion: null,
      ok: false,
      reason: resolved.reason ?? `no executable found for ${current.binary}`,
    };
  }
  const verification = verifyHarnessConnection(
    specForHarness(state, current, {
      binaryPath: resolved.binaryPath,
      skippedPermissions: false,
    }),
    current.dialect,
    { harnessId: current.id }
  );
  return {
    ...base,
    detectedVersion: verification.detectedVersion,
    ok: verification.ok,
    ...(verification.ok
      ? {}
      : { reason: verification.reason ?? "verify failed" }),
  };
};

export const createHarnessRegistry = (
  options: CreateHarnessRegistryOptions = {}
): HarnessRegistry => {
  const scriptPath = options.harnessScriptPath;
  // Compat-aware preflight by default; an injected legacy probe is wrapped
  // (its result has no version/protocol detail but keeps the same verdict).
  const preflight: HarnessPreflightProbe =
    options.preflight ??
    (options.probe === undefined
      ? (spec, harnessId) => runHarnessPreflight(spec, { harnessId })
      : (spec) => {
          const result = options.probe?.(spec) ?? { ok: false };
          return {
            blocked: false,
            ok: result.ok,
            ...(result.reason === undefined ? {} : { reason: result.reason }),
          };
        });
  const state: HarnessRegistryState = {
    binaryOverrides: options.binaryOverrides ?? {},
    defaultHarnessId: options.defaultHarnessId ?? "vibe-acp",
    descriptors: new Map(),
    environment: options.environment ?? toHarnessEnvironment(process.env),
    homeDir: options.homeDir,
    installer: options.installer,
    preflight,
    probes: new Map<AcpHarnessId, HarnessCandidateResolution>(),
    providers: [...(options.registeredProviders ?? [])],
    providersById: new Map<string, RegisteredProviderSpec>(
      (options.registeredProviders ?? []).map((spec) => [spec.id, spec])
    ),
    scriptMode: scriptPath !== undefined && isHarnessScriptPath(scriptPath),
    scriptPath,
  };
  state.descriptors = buildDescriptors(state);

  /** Rebuilds descriptors and drops cached probes after any state change. */
  const rebuildResolutions = (): void => {
    state.descriptors = buildDescriptors(state);
    state.probes.clear();
  };

  const refreshBinaryOverrides = (
    overrides: Partial<Record<AcpHarnessId, string>>
  ): void => {
    state.binaryOverrides = overrides;
    rebuildResolutions();
  };

  const refreshRegisteredProviders = (
    providers: readonly RegisteredProviderSpec[]
  ): void => {
    state.providers = [...providers];
    state.providersById.clear();
    for (const spec of state.providers) {
      state.providersById.set(spec.id, spec);
    }
    rebuildResolutions();
  };

  /** Re-resolves candidates after a managed install/uninstall changed state. */
  const refreshManagedInstalls = (): void => {
    rebuildResolutions();
  };

  const descriptor = (
    harnessId: string | null | undefined
  ): HarnessDescriptor => descriptorFor(state, harnessId);

  const launch = (request: HarnessLaunchRequest): HarnessResolvedLaunch => {
    const current = descriptor(request.harnessId);
    const skippedPermissions =
      request.permissionMode === "full_access" &&
      current.supportsSkipPermissions;
    const resolved = resolveCandidate(state, current);
    const spec = specForHarness(state, current, {
      binaryPath: resolved.binaryPath,
      skippedPermissions,
    });
    return {
      binaryPath: resolved.binaryPath,
      dialect: current.dialect,
      harnessId: current.id,
      label: current.label,
      skippedPermissions,
      spec,
      ...(resolved.ok
        ? {}
        : {
            unavailableReason: resolved.reason ?? "harness unavailable",
          }),
    };
  };

  const availability = (): readonly HarnessAvailabilityDto[] =>
    allHarnessIds(state).map((id) => availabilityEntry(state, id));

  return {
    availability,
    defaultHarnessId: state.defaultHarnessId,
    refreshBinaryOverrides,
    refreshManagedInstalls,
    refreshRegisteredProviders,
    verify: (harnessId) => verifyHarness(state, harnessId),
    descriptor,
    dialect: (harnessId) => descriptor(harnessId).dialect,
    // Live view: provider refreshes change the id set without rebuilding.
    get ids() {
      return allHarnessIds(state);
    },
    launch,
    normalize: (harnessId) => normalizeHarnessId(state, harnessId),
    scriptMode: state.scriptMode,
  };
};
