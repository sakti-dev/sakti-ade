import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import type {
  HarnessAvailabilityDto,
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
  RegisteredProviderSpec,
} from "./harness-contracts.ts";
import type { HarnessLaunchSpec } from "./launch-spec.ts";
import {
  isHarnessScriptPath,
  resolveHarnessLaunchSpec,
} from "./launch-spec.ts";

/**
 * Harness registry (Ticket 05): replaces the hardcoded `vibe-acp` launch with a
 * registry of ACP harnesses (`vibe-acp`, Antigravity `agy acp`), a test script
 * mode, multi-candidate binary resolution with `initialize` preflight, and the
 * environment scrubbing Antigravity needs to reach the host keyring.
 */

export type HarnessEnvironment = Readonly<Record<string, string>>;

export interface HarnessProbeResult {
  readonly ok: boolean;
  readonly reason?: string | undefined;
}

export type HarnessProbe = (spec: HarnessLaunchSpec) => HarnessProbeResult;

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
 * Candidate executables for one binary, best first. A GUI-launched Electron
 * app inherits a minimal `PATH`, so `~/.local/bin` (uv/pipx) and
 * `~/.nix-profile/bin` are probed before `PATH` entries, and a
 * user-configured override wins outright.
 */
export const harnessBinaryCandidates = (
  binary: string,
  options: {
    readonly override?: string | undefined;
    readonly environment?: HarnessEnvironment | undefined;
    readonly homeDir?: string | undefined;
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
 * Default preflight: spawn the candidate and require a real `initialize`
 * response, so a broken PATH entry (stale Nix store build, wrapper that exits)
 * never wins over a working binary further down the list.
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
  readonly defaultHarnessId?: AcpHarnessId | undefined;
  readonly registeredProviders?: readonly RegisteredProviderSpec[] | undefined;
  readonly installer?: HarnessInstaller | undefined;
}

const antigravityArgs = ["acp", "--disable-telemetry"] as const;

export const createHarnessRegistry = (
  options: CreateHarnessRegistryOptions = {}
): HarnessRegistry => {
  const environment = options.environment ?? toHarnessEnvironment(process.env);
  const scriptPath = options.harnessScriptPath;
  const scriptMode =
    scriptPath !== undefined && isHarnessScriptPath(scriptPath);
  const probe = options.probe ?? probeHarnessInitialize;
  const defaultHarnessId = options.defaultHarnessId ?? "vibe-acp";
  // Mutable so Settings can repoint a harness at a user-supplied binary
  // without rebuilding the layer (and losing warm workspace connections).
  let binaryOverrides = options.binaryOverrides;

  const descriptorFor = (harnessId: AcpHarnessId): HarnessDescriptor => {
    const dialect = dialectForHarnessId(harnessId);
    const binary = harnessId === "vibe-acp" ? "vibe-acp" : "agy";
    const displayCommand =
      harnessId === "vibe-acp"
        ? binary
        : [binary, ...antigravityArgs].join(" ");
    if (scriptMode) {
      return {
        baseArgs: [],
        binary,
        candidates: [scriptPath],
        dialect,
        displayCommand,
        id: harnessId,
        label: dialect.label,
        // The flag reaches the mock process argv so tests can assert the
        // conditional `--dangerously-skip-permissions` spawn exactly.
        supportsSkipPermissions: harnessId === "antigravity",
      };
    }
    if (harnessId === "vibe-acp") {
      return {
        baseArgs: [],
        binary,
        candidates: harnessBinaryCandidates(binary, {
          environment,
          ...(binaryOverrides?.["vibe-acp"] === undefined
            ? {}
            : { override: binaryOverrides["vibe-acp"] }),
          ...(options.homeDir === undefined
            ? {}
            : { homeDir: options.homeDir }),
        }),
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
      candidates: harnessBinaryCandidates(binary, {
        environment,
        ...(binaryOverrides?.antigravity === undefined
          ? {}
          : { override: binaryOverrides.antigravity }),
        ...(options.homeDir === undefined ? {} : { homeDir: options.homeDir }),
      }),
      dialect,
      displayCommand,
      id: harnessId,
      label: dialect.label,
      scrubEnvironment: scrubAntigravityAcpEnvironment,
      supportsSkipPermissions: true,
    };
  };

  const buildDescriptors = (): Map<AcpHarnessId, HarnessDescriptor> =>
    new Map(ACP_HARNESS_IDS.map((id) => [id, descriptorFor(id)]));

  let descriptors = buildDescriptors();

  const refreshBinaryOverrides = (
    overrides: Partial<Record<AcpHarnessId, string>>
  ): void => {
    binaryOverrides = overrides;
    descriptors = buildDescriptors();
    probes.clear();
  };

  const normalize = (harnessId: string | null | undefined): AcpHarnessId =>
    isAcpHarnessId(harnessId) ? harnessId : defaultHarnessId;

  const descriptor = (
    harnessId: string | null | undefined
  ): HarnessDescriptor =>
    descriptors.get(normalize(harnessId)) as HarnessDescriptor;

  const specFor = (
    current: HarnessDescriptor,
    launchOptions: {
      readonly skippedPermissions: boolean;
      readonly binaryPath?: string | undefined;
    }
  ): HarnessLaunchSpec => {
    const args = [
      ...current.baseArgs,
      ...(launchOptions.skippedPermissions && current.supportsSkipPermissions
        ? ["--dangerously-skip-permissions"]
        : []),
    ];
    if (scriptMode) {
      const scriptEnvironment: Record<string, string> = {
        ...environment,
        ...(current.id === "antigravity"
          ? { SAKTI_MOCK_HARNESS: "antigravity" }
          : {}),
      };
      return resolveHarnessLaunchSpec(
        launchOptions.binaryPath ?? (current.candidates[0] as string),
        { args, env: scriptEnvironment }
      );
    }
    const binaryPath =
      launchOptions.binaryPath ?? (current.candidates[0] as string);
    const base = resolveHarnessLaunchSpec(binaryPath, { args });
    if (current.scrubEnvironment === undefined) {
      return base;
    }
    return {
      ...base,
      env: current.scrubEnvironment(environment),
    };
  };

  const probes = new Map<
    AcpHarnessId,
    { readonly binaryPath: string; readonly result: HarnessProbeResult }
  >();

  /**
   * First candidate that answers `initialize`; when every candidate fails,
   * the first existing one is still returned so the spawn error reaches the
   * user instead of being swallowed by the registry.
   */
  const resolveCandidate = (
    current: HarnessDescriptor
  ): { readonly binaryPath: string; readonly result: HarnessProbeResult } => {
    const cached = probes.get(current.id);
    if (cached !== undefined) {
      return cached;
    }
    let firstExisting: string | null = null;
    let lastReason = `no executable found for ${current.binary}`;
    for (const candidate of current.candidates) {
      const exists = scriptMode
        ? fs.existsSync(candidate)
        : isExecutableFile(candidate);
      if (!exists) {
        continue;
      }
      firstExisting ??= candidate;
      const result = probe(
        specFor(current, { binaryPath: candidate, skippedPermissions: false })
      );
      if (result.ok) {
        const resolved = { binaryPath: candidate, result };
        probes.set(current.id, resolved);
        return resolved;
      }
      lastReason = result.reason ?? lastReason;
    }
    const fallback = {
      binaryPath: firstExisting ?? current.binary,
      result: { ok: false, reason: lastReason },
    };
    probes.set(current.id, fallback);
    return fallback;
  };

  const launch = (request: HarnessLaunchRequest): HarnessResolvedLaunch => {
    const current = descriptor(request.harnessId);
    const skippedPermissions =
      request.permissionMode === "full_access" &&
      current.supportsSkipPermissions;
    const resolved = resolveCandidate(current);
    const spec = specFor(current, {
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
      ...(resolved.result.ok
        ? {}
        : {
            unavailableReason: resolved.result.reason ?? "harness unavailable",
          }),
    };
  };

  const availability = (): readonly HarnessAvailabilityDto[] =>
    ACP_HARNESS_IDS.map((id) => {
      const current = descriptors.get(id) as HarnessDescriptor;
      const resolved = resolveCandidate(current);
      const reason = resolved.result.ok ? undefined : resolved.result.reason;
      const signInRequired =
        reason !== undefined && AUTH_REASON_PATTERN.test(reason);
      return {
        available: resolved.result.ok,
        binaryPath: resolved.result.ok ? resolved.binaryPath : null,
        command: current.displayCommand,
        // Availability is registry-only; the hub merges the cached catalog.
        configOptions: [],
        id: current.id,
        label: current.label,
        promptSteers: current.dialect.promptSteers,
        signInRequired,
        ...(reason === undefined
          ? {}
          : {
              reason: signInRequired
                ? (current.dialect.unauthenticated?.message ?? reason)
                : reason,
            }),
      };
    });

  return {
    availability,
    defaultHarnessId,
    refreshBinaryOverrides,
    descriptor,
    dialect: (harnessId) => descriptor(harnessId).dialect,
    ids: ACP_HARNESS_IDS,
    launch,
    normalize,
    scriptMode,
  };
};
