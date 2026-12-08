import { spawnSync } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import manifest from "./codedb-manifest.json";

/**
 * Two-layer `codedb` provisioner, mirroring `harness`'s `codedb_bundle`:
 *
 * - **Bundled**: `<Resources>/bin/codedb`, fixed per desktop build by
 *   `apps/desktop/scripts/fetch-codedb.mjs`, so agents have `codedb` from the
 *   first launch, offline included.
 * - **Managed**: `~/.sakti/tools/bin/codedb`, seeded from the bundle when the
 *   bundle is newer, otherwise installed from `codedb`'s GitHub releases when
 *   missing and replaced when a newer release is out. Every asset is checked
 *   against the release's `checksums.sha256` and must answer `--version`
 *   before it is swapped in.
 * - **`PATH`**: [`composedCodedbPath`] appends the managed directory *last*,
 *   after the user's own directories, so a `codedb` the user installed
 *   themselves still wins.
 *
 * Set `SAKTI_CODEDB_AUTO_INSTALL=0` to leave `codedb` alone entirely.
 *
 * Every function takes an options object so tests (and unusual installs) can
 * inject a temp directory, a stub binary, and a stub network without touching
 * `~/.sakti` or GitHub.
 */

const CODEDB_RELEASES = "https://github.com/justrach/codedb/releases/download";
const CODEDB_LATEST_RELEASE =
  "https://api.github.com/repos/justrach/codedb/releases/latest";
const CODEDB_USER_AGENT = "sakti-code-codedb-provisioner";
const AUTO_INSTALL_ENV = "SAKTI_CODEDB_AUTO_INSTALL";
const CHECKSUMS_ASSET = "checksums.sha256";
const HEX_DIGEST_PATTERN = /^[\da-f]{64}$/u;
const VERSION_PART_PATTERN = /^\d+$/u;
/** Values that switch the provisioner off, next to the documented `0`. */
const AUTO_INSTALL_OFF = new Set(["0", "false", "no", "off"]);

/** Delay before the first background update check: never blocks startup. */
export const CODEDB_INITIAL_DELAY_MS = 30_000;
/** How often a long-running runtime looks for a newer `codedb`. */
export const CODEDB_CHECK_INTERVAL_MS = 60 * 60 * 1000;
/** At most one check every ten minutes, shared with the hourly loop. */
export const CODEDB_CHECK_DEBOUNCE_MS = 10 * 60 * 1000;
/** Bound on the `--version` execution gate. */
export const CODEDB_VERSION_TIMEOUT_MS = 5000;
/** Release assets are ~20 MB; anything past this is not a codedb build. */
export const CODEDB_MAX_ASSET_BYTES = 256 * 1024 * 1024;

/** A dotted-numeric version, e.g. `0.2.5866` as `[0, 2, 5866]`. */
export type CodedbVersion = readonly number[];

/** Where a resolved `codedb` came from, for diagnostics and precedence tests. */
export type CodedbSource = "path" | "managed" | "bundled";

export interface CodedbResolution {
  readonly path: string;
  readonly source: CodedbSource;
}

export type CodedbEnvironment = Readonly<Record<string, string | undefined>>;

export type CodedbEvent =
  | {
      readonly type: "seeded";
      readonly from: string | null;
      readonly to: string;
    }
  | {
      readonly type: "installed";
      readonly from: string | null;
      readonly to: string;
    }
  | { readonly type: "current"; readonly version: string }
  | { readonly type: "failed"; readonly message: string };

/** Bundle manifest: the release the desktop package ships. */
export interface CodedbManifest {
  readonly repository: string;
  readonly tag: string;
  readonly version: string;
  /** SHA-256 of each release asset, keyed by release asset name. */
  readonly checksums: Readonly<Record<string, string>>;
}

const CODEDB_ASSETS: Readonly<Record<string, string>> = {
  "darwin-arm64": "codedb-darwin-arm64",
  "darwin-x64": "codedb-darwin-x86_64",
  "linux-arm64": "codedb-linux-arm64",
  "linux-x64": "codedb-linux-x86_64",
  "win32-x64": "codedb-windows-x86_64.exe",
};

/**
 * The release this desktop build pins. Source of truth for
 * `apps/desktop/scripts/fetch-codedb.mjs`, and the tag/digest fallback when the
 * GitHub API is rate-limited but the release assets are still reachable.
 */
export const CODEDB_MANIFEST: CodedbManifest = manifest;

export interface CodedbOptions {
  /** Parent environment; defaults to `process.env`. */
  readonly environment?: CodedbEnvironment | undefined;
  /** Defaults to `process.platform`. */
  readonly platform?: NodeJS.Platform | undefined;
  /** Defaults to `process.arch`. */
  readonly arch?: string | undefined;
  /** Defaults to `os.homedir()`. */
  readonly homeDir?: string | undefined;
  /** Defaults to `<home>/.sakti/tools/bin`. */
  readonly managedDir?: string | undefined;
  /**
   * The bundle to seed from; defaults to `<Resources>/bin/codedb`, and `null`
   * says this process ships no bundle (plain Node, tests).
   */
  readonly bundledPath?: string | null | undefined;
  /** Overrides `SAKTI_CODEDB_AUTO_INSTALL`, which is on unless it is `0`. */
  readonly autoInstall?: boolean | undefined;
  readonly fetchReleaseTag?: (() => Promise<string>) | undefined;
  readonly fetchBytes?: ((url: string) => Promise<Uint8Array>) | undefined;
  /** Replacement for spawning `<binary> --version`; defaults to the real run. */
  readonly readVersion?:
    | ((binaryPath: string) => CodedbVersion | null)
    | undefined;
  readonly onEvent?: ((event: CodedbEvent) => void) | undefined;
  /** Clock for the shared check debounce; defaults to `Date.now`. */
  readonly now?: (() => number) | undefined;
  readonly initialDelayMs?: number | undefined;
  readonly checkIntervalMs?: number | undefined;
  readonly checkDebounceMs?: number | undefined;
  readonly versionTimeoutMs?: number | undefined;
  readonly maxAssetBytes?: number | undefined;
}

const messageOf = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

const displayVersion = (version: CodedbVersion | null): string | null =>
  version === null ? null : version.join(".");

/**
 * First dotted-numeric word in `--version` output or a release tag:
 * `0.2.5866` / `v0.2.5866` / `codedb 0.2.5866` -> `[0, 2, 5866]`.
 */
export const parseCodedbVersion = (text: string): CodedbVersion | null => {
  for (const word of text.split(/\s+/u)) {
    const parts = word.replace(/^v/u, "").split(".");
    if (parts.length < 2) {
      continue;
    }
    if (!parts.every((part) => VERSION_PART_PATTERN.test(part))) {
      continue;
    }
    return parts.map(Number);
  }
  return null;
};

/**
 * Dotted-numeric comparison, component by component, so `0.2.10` beats
 * `0.2.9`. A missing component counts as zero (`1.2` equals `1.2.0`).
 */
export const compareCodedbVersions = (
  left: CodedbVersion,
  right: CodedbVersion
): number => {
  const length = Math.max(left.length, right.length);
  for (let index = 0; index < length; index += 1) {
    const a = left[index] ?? 0;
    const b = right[index] ?? 0;
    if (a !== b) {
      return a < b ? -1 : 1;
    }
  }
  return 0;
};

/** Release asset for this machine, or `null` where codedb ships no build. */
export const codedbAssetName = (options: CodedbOptions = {}): string | null =>
  CODEDB_ASSETS[
    `${options.platform ?? process.platform}-${options.arch ?? process.arch}`
  ] ?? null;

/** `codedb.exe` on Windows, `codedb` everywhere else. */
export const codedbBinaryName = (options: CodedbOptions = {}): string =>
  (options.platform ?? process.platform) === "win32" ? "codedb.exe" : "codedb";

/** `~/.sakti/tools/bin`, whether or not it exists yet. */
export const managedCodedbDir = (options: CodedbOptions = {}): string =>
  options.managedDir ??
  path.join(options.homeDir ?? os.homedir(), ".sakti", "tools", "bin");

/** The managed `codedb` the runtime seeds and updates. */
export const managedCodedbPath = (options: CodedbOptions = {}): string =>
  path.join(managedCodedbDir(options), codedbBinaryName(options));

/**
 * Electron's `Resources` directory. Absent outside a packaged app (tests,
 * plain Node), which is also when there is no bundled `codedb` to seed from.
 */
const electronResourcesPath = (): string | null => {
  const { resourcesPath } = process as NodeJS.Process & {
    readonly resourcesPath?: string;
  };
  return resourcesPath === undefined || resourcesPath.length === 0
    ? null
    : resourcesPath;
};

/** `<Resources>/bin/codedb` for a packaged app; `null` when there is none. */
export const bundledCodedbPath = (
  options: CodedbOptions = {}
): string | null => {
  if (options.bundledPath !== undefined) {
    return options.bundledPath;
  }
  const resources = electronResourcesPath();
  return resources === null
    ? null
    : path.join(resources, "bin", codedbBinaryName(options));
};

/** Whether the provisioner may seed or install `codedb` at all. */
export const codedbAutoInstallEnabled = (
  options: CodedbOptions = {}
): boolean => {
  if (options.autoInstall !== undefined) {
    return options.autoInstall;
  }
  const environment = options.environment ?? process.env;
  const value = (environment[AUTO_INSTALL_ENV] ?? "").trim().toLowerCase();
  return !AUTO_INSTALL_OFF.has(value);
};

const isExecutableFile = (candidate: string): boolean => {
  try {
    const real = fs.realpathSync(candidate);
    if (!fs.statSync(real).isFile()) {
      return false;
    }
    fs.accessSync(real, fs.constants.X_OK);
    return true;
  } catch {
    return false;
  }
};

/**
 * The `codedb` to spawn, best first: a `codedb` the user installed on `PATH`,
 * then the managed copy, then the read-only bundle. `null` when this machine
 * has none of the three.
 */
export const resolveCodedbBinary = (
  options: CodedbOptions = {}
): CodedbResolution | null => {
  const binary = codedbBinaryName(options);
  const environment = options.environment ?? process.env;
  for (const entry of (environment["PATH"] ?? "").split(path.delimiter)) {
    if (entry.length === 0) {
      continue;
    }
    const candidate = path.join(entry, binary);
    if (isExecutableFile(candidate)) {
      return { path: candidate, source: "path" };
    }
  }
  const managed = managedCodedbPath(options);
  if (isExecutableFile(managed)) {
    return { path: managed, source: "managed" };
  }
  const bundled = bundledCodedbPath(options);
  if (bundled !== null && isExecutableFile(bundled)) {
    return { path: bundled, source: "bundled" };
  }
  return null;
};

/**
 * `PATH` for a harness subprocess: the existing entries, then the managed
 * directory **last**, so a `codedb` the user installed themselves always wins.
 */
export const composedCodedbPath = (
  existingPath?: string | null,
  options: CodedbOptions = {}
): string => {
  const managed = managedCodedbDir(options);
  const entries = (existingPath ?? "")
    .split(path.delimiter)
    .filter((entry) => entry.length > 0);
  if (entries.includes(managed)) {
    return entries.join(path.delimiter);
  }
  entries.push(managed);
  return entries.join(path.delimiter);
};

/**
 * The version an installed `codedb` reports, or `null` when it does not run.
 * This is the execution gate: a binary that cannot answer `--version` on this
 * machine is never installed.
 */
export const readCodedbVersion = (
  binaryPath: string,
  options: CodedbOptions = {}
): CodedbVersion | null => {
  if (options.readVersion !== undefined) {
    return options.readVersion(binaryPath);
  }
  const result = spawnSync(binaryPath, ["--version"], {
    encoding: "utf-8",
    stdio: ["ignore", "pipe", "ignore"],
    timeout: options.versionTimeoutMs ?? CODEDB_VERSION_TIMEOUT_MS,
  });
  if (result.error !== undefined && result.error !== null) {
    return null;
  }
  if (result.status !== 0) {
    return null;
  }
  return parseCodedbVersion(
    typeof result.stdout === "string" ? result.stdout : ""
  );
};

const sha256Hex = (bytes: Uint8Array): string =>
  createHash("sha256").update(bytes).digest("hex");

/** SHA-256 the release lists for `asset`, or `null` when it lists none. */
const listedChecksum = (checksums: string, asset: string): string | null => {
  for (const line of checksums.split("\n")) {
    const [digest, file] = line.trim().split(/\s+/u);
    if (digest === undefined || file === undefined) {
      continue;
    }
    if (file.replace(/^\*/u, "") !== asset) {
      continue;
    }
    const lowered = digest.toLowerCase();
    if (HEX_DIGEST_PATTERN.test(lowered)) {
      return lowered;
    }
  }
  return null;
};

const decodeText = (bytes: Uint8Array): string =>
  new TextDecoder().decode(bytes);

const defaultFetchReleaseTag = async (): Promise<string> => {
  const response = await fetch(CODEDB_LATEST_RELEASE, {
    headers: {
      accept: "application/vnd.github+json",
      "user-agent": CODEDB_USER_AGENT,
    },
  });
  if (!response.ok) {
    throw new Error(
      `codedb release lookup failed: ${response.status} ${CODEDB_LATEST_RELEASE}`
    );
  }
  const body = (await response.json()) as { readonly tag_name?: unknown };
  if (typeof body.tag_name !== "string") {
    throw new TypeError("the codedb release has no tag name");
  }
  return body.tag_name;
};

const defaultFetchBytes = async (url: string): Promise<Uint8Array> => {
  const response = await fetch(url, {
    headers: { "user-agent": CODEDB_USER_AGENT },
    redirect: "follow",
  });
  if (!response.ok) {
    throw new Error(`codedb download failed: ${response.status} ${url}`);
  }
  return new Uint8Array(await response.arrayBuffer());
};

const fetchBytes = (url: string, options: CodedbOptions): Promise<Uint8Array> =>
  options.fetchBytes === undefined
    ? defaultFetchBytes(url)
    : options.fetchBytes(url);

const emit = (options: CodedbOptions, event: CodedbEvent): void => {
  if (options.onEvent !== undefined) {
    options.onEvent(event);
    return;
  }
  if (event.type === "failed") {
    console.warn("[codedb]", event.message);
  }
};

/**
 * Stage beside the target, require the staged binary to answer `--version`,
 * then rename over the target, so a `codedb` an agent is running keeps its
 * (unlinked) inode. The staged file is removed on every failure path.
 */
const installCodedbBytes = (
  bytes: Uint8Array,
  target: string,
  options: CodedbOptions
): CodedbVersion => {
  const dir = path.dirname(target);
  fs.mkdirSync(dir, { recursive: true });
  const staged = path.join(dir, `.codedb.${randomUUID()}.tmp`);
  try {
    fs.writeFileSync(staged, bytes, { mode: 0o755 });
    const version = readCodedbVersion(staged, options);
    if (version === null) {
      throw new Error("the downloaded codedb does not run on this computer");
    }
    fs.renameSync(staged, target);
    return version;
  } catch (error) {
    fs.rmSync(staged, { force: true });
    throw error;
  }
};

export interface CodedbSeedOutcome {
  readonly from: CodedbVersion | null;
  readonly to: CodedbVersion;
}

/**
 * Copy the bundled `codedb` into the managed directory when the managed copy
 * is missing or older than the bundle. No network: agents get `codedb` on an
 * offline first launch. `null` when this build has nothing to seed or the
 * managed copy is already at least as new.
 */
export const seedManagedCodedb = (
  options: CodedbOptions = {}
): CodedbSeedOutcome | null => {
  if (!codedbAutoInstallEnabled(options)) {
    return null;
  }
  const bundled = bundledCodedbPath(options);
  if (bundled === null) {
    return null;
  }
  const shipped = readCodedbVersion(bundled, options);
  if (shipped === null) {
    return null;
  }
  const managed = managedCodedbPath(options);
  const current = fs.existsSync(managed)
    ? readCodedbVersion(managed, options)
    : null;
  if (current !== null && compareCodedbVersions(current, shipped) >= 0) {
    return null;
  }
  const installed = installCodedbBytes(
    fs.readFileSync(bundled),
    managed,
    options
  );
  return { from: current, to: installed };
};

export type CodedbEnsureOutcome =
  | { readonly status: "current"; readonly version: CodedbVersion }
  | {
      readonly status: "installed";
      readonly from: CodedbVersion | null;
      readonly to: CodedbVersion;
    };

/**
 * One install decision is shared per managed directory (the hourly loop and
 * every session-start nudge race on the same promise), so a burst of nudges
 * never runs two downloads.
 */
const installsInFlight = new Map<string, Promise<CodedbEnsureOutcome | null>>();
/** Last check per managed directory, so the nudges and the loop never overlap. */
const lastCheckAt = new Map<string, number>();

const checkKey = (options: CodedbOptions): string => managedCodedbPath(options);

const claimCheck = (
  key: string,
  debounceMs: number,
  now: () => number
): boolean => {
  const last = lastCheckAt.get(key);
  const timestamp = now();
  if (last !== undefined && timestamp - last < debounceMs) {
    return false;
  }
  lastCheckAt.set(key, timestamp);
  return true;
};

/**
 * The release tag to install: `releases/latest`, or the pinned tag when the
 * API is unreachable or rate-limited but the release assets still are.
 */
const resolveReleaseTag = async (options: CodedbOptions): Promise<string> => {
  try {
    return await (options.fetchReleaseTag === undefined
      ? defaultFetchReleaseTag()
      : options.fetchReleaseTag());
  } catch {
    return CODEDB_MANIFEST.tag;
  }
};

/** SHA-256 for `asset`, from the release list or the manifest pin. */
const expectedChecksum = async (
  tag: string,
  asset: string,
  options: CodedbOptions
): Promise<string> => {
  try {
    const listed = listedChecksum(
      decodeText(
        await fetchBytes(
          `${CODEDB_RELEASES}/${tag}/${CHECKSUMS_ASSET}`,
          options
        )
      ),
      asset
    );
    if (listed !== null) {
      return listed;
    }
  } catch {
    // No release checksum list: fall back to the digest pinned in the manifest.
  }
  const pinned = CODEDB_MANIFEST.checksums[asset];
  if (pinned === undefined) {
    throw new Error(`codedb ${tag} lists no checksum for ${asset}`);
  }
  return pinned.toLowerCase();
};

const installLatest = async (
  options: CodedbOptions
): Promise<CodedbEnsureOutcome | null> => {
  const asset = codedbAssetName(options);
  if (asset === null) {
    return null;
  }
  const managed = managedCodedbPath(options);
  const tag = await resolveReleaseTag(options);
  const latest = parseCodedbVersion(tag);
  if (latest === null) {
    throw new Error(`the codedb release tag ${tag} is not a version`);
  }
  const current = fs.existsSync(managed)
    ? readCodedbVersion(managed, options)
    : null;
  if (current !== null && compareCodedbVersions(current, latest) >= 0) {
    return { status: "current", version: current };
  }
  const expected = await expectedChecksum(tag, asset, options);
  const bytes = await fetchBytes(`${CODEDB_RELEASES}/${tag}/${asset}`, options);
  if (bytes.byteLength > (options.maxAssetBytes ?? CODEDB_MAX_ASSET_BYTES)) {
    throw new Error("the codedb download is too large");
  }
  if (sha256Hex(bytes) !== expected) {
    throw new Error(`the codedb ${tag} download failed its checksum`);
  }
  const installed = installCodedbBytes(bytes, managed, options);
  return { status: "installed", from: current, to: installed };
};

/**
 * Install `codedb` when it is missing, or replace it when a newer release is
 * out. A failed check throws and leaves the installed copy untouched; `null`
 * means nothing was done (auto-install off, no build for this machine).
 */
export const ensureManagedCodedb = (
  options: CodedbOptions = {}
): Promise<CodedbEnsureOutcome | null> => {
  if (!codedbAutoInstallEnabled(options)) {
    return Promise.resolve(null);
  }
  const key = checkKey(options);
  const inFlight = installsInFlight.get(key);
  if (inFlight !== undefined) {
    return inFlight;
  }
  const run = installLatest(options).finally(() => {
    installsInFlight.delete(key);
  });
  installsInFlight.set(key, run);
  return run;
};

/** One background check; never throws, so a startup nudge cannot fail a turn. */
const checkOnce = async (options: CodedbOptions): Promise<void> => {
  try {
    const outcome = await ensureManagedCodedb(options);
    if (outcome === null) {
      return;
    }
    if (outcome.status === "installed") {
      emit(options, {
        from: displayVersion(outcome.from),
        to: displayVersion(outcome.to) ?? "",
        type: "installed",
      });
      return;
    }
    emit(options, {
      type: "current",
      version: displayVersion(outcome.version) ?? "",
    });
  } catch (error) {
    emit(options, { message: messageOf(error), type: "failed" });
  }
};

export interface CodedbUpdater {
  /** Stops the scheduled checks; safe to call more than once. */
  readonly stop: () => void;
}

/**
 * Keep `codedb` installed and current for the life of the runtime: seed the
 * managed copy from the bundle (synchronously, so a first launch has `codedb`
 * even offline), then check GitHub after [`CODEDB_INITIAL_DELAY_MS`] and every
 * [`CODEDB_CHECK_INTERVAL_MS`] after that. Never blocks startup, and the timer
 * is unref'd so it never holds a process open.
 */
export const keepCodedbCurrent = (
  options: CodedbOptions = {}
): CodedbUpdater => {
  let stopped = false;
  let timer: ReturnType<typeof setTimeout> | undefined;

  const stop = (): void => {
    stopped = true;
    if (timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
  };

  const schedule = (delayMs: number, task: () => Promise<void>): void => {
    if (stopped) {
      return;
    }
    timer = setTimeout(() => {
      timer = undefined;
      void task();
    }, delayMs);
    timer.unref();
  };

  const runCheck = async (): Promise<void> => {
    if (stopped) {
      return;
    }
    // Shares the debounce window with `maybeCheckCodedbSoon`, so a session
    // starting right after a loop check does not download again.
    lastCheckAt.set(checkKey(options), (options.now ?? Date.now)());
    await checkOnce(options);
    schedule(options.checkIntervalMs ?? CODEDB_CHECK_INTERVAL_MS, runCheck);
  };

  if (!codedbAutoInstallEnabled(options)) {
    return { stop };
  }
  try {
    const seeded = seedManagedCodedb(options);
    if (seeded !== null) {
      emit(options, {
        from: displayVersion(seeded.from),
        to: displayVersion(seeded.to) ?? "",
        type: "seeded",
      });
    }
  } catch (error) {
    emit(options, { message: messageOf(error), type: "failed" });
  }
  schedule(options.initialDelayMs ?? CODEDB_INITIAL_DELAY_MS, runCheck);
  return { stop };
};

/**
 * Look for a newer `codedb` right now — a session is starting, or the desktop
 * app was just updated — at most once every
 * [`CODEDB_CHECK_DEBOUNCE_MS`], sharing that window with the hourly loop.
 * Never blocks and never rejects.
 */
export const maybeCheckCodedbSoon = (
  options: CodedbOptions = {}
): Promise<void> => {
  if (!codedbAutoInstallEnabled(options)) {
    return Promise.resolve();
  }
  const debounceMs = options.checkDebounceMs ?? CODEDB_CHECK_DEBOUNCE_MS;
  if (!claimCheck(checkKey(options), debounceMs, options.now ?? Date.now)) {
    return Promise.resolve();
  }
  return checkOnce(options);
};
