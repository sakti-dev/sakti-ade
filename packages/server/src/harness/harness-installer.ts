import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import fs from "node:fs";
import path from "node:path";
import { gunzipSync, inflateRawSync } from "node:zlib";

import { Effect } from "effect";

import type { AcpRegistryAgentDto, HarnessInstallState } from "../protocol.ts";
import {
  isVerifiedRegistryAgent,
  resolveRegistryAgentId,
  verifiedRegistryAgent,
} from "./harness-compatibility.ts";
import type {
  HarnessInstallProgress,
  HarnessInstallResult,
  HarnessInstaller,
  ManagedInstallStatus,
  RegisteredProviderSpec,
} from "./harness-contracts.ts";

/**
 * Managed ACP harness installer: explicit-install-only support for ACP
 * Registry distributions (`binary` -> `npx` -> `uvx`), with a TTL-cached
 * registry fetch (offline disk-cache fallback), SHA-256 verified downloads,
 * safe archive extraction, a standalone `uv` bootstrap, and per-harness
 * install serialization. Nothing here installs automatically; installs run
 * only through `install(spec)`.
 */

export const DEFAULT_ACP_REGISTRY_URL =
  "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json";

export const REGISTRY_CACHE_TTL_MS = 5 * 60 * 1000;

const COMMAND_TIMEOUT_MS = 10 * 60 * 1000;
const UV_CHECK_TIMEOUT_MS = 15_000;

const CACHE_DIR_NAME = "_cache";
const TOOLS_DIR_NAME = "_tools";
const REGISTRY_CACHE_FILE = "registry.json";
const INSTALL_COMPLETE_FILE = ".install-complete.json";
const INSTALL_ERROR_FILE = ".install-error.json";
const CURRENT_POINTER_FILE = "current";

/** Platform/arch the installer resolves registry binary targets for. */
export interface HarnessInstallerPlatform {
  readonly os: "linux" | "darwin" | "windows";
  readonly arch: "x86_64" | "aarch64";
}

/** Registry binary target key, e.g. `linux-x86_64`. */
export const platformTargetFor = (platform: HarnessInstallerPlatform): string =>
  `${platform.os}-${platform.arch}`;

const nodeOsName = (): HarnessInstallerPlatform["os"] => {
  if (process.platform === "win32") {
    return "windows";
  }
  if (process.platform === "darwin") {
    return "darwin";
  }
  return "linux";
};

const defaultPlatform = (): HarnessInstallerPlatform => ({
  arch: process.arch === "arm64" ? "aarch64" : "x86_64",
  os: nodeOsName(),
});

/** Astral standalone `uv` release asset triple for a platform. */
const astralUvTargetFor = (platform: HarnessInstallerPlatform): string => {
  const arch = platform.arch === "aarch64" ? "aarch64" : "x86_64";
  switch (platform.os) {
    case "darwin": {
      return `${arch}-apple-darwin`;
    }
    case "windows": {
      return `${arch}-pc-windows-msvc`;
    }
    default: {
      return `${arch}-unknown-linux-gnu`;
    }
  }
};

export interface CommandRunResult {
  readonly code: number;
  readonly stdout: string;
  readonly stderr: string;
}

/** Injectable process runner (`npm`, `uv`, ...); hermetic for unit tests. */
export type CommandRunner = (
  command: string,
  args: readonly string[],
  options: {
    readonly cwd?: string | undefined;
    readonly env?: Readonly<Record<string, string>> | undefined;
    readonly timeoutMs?: number | undefined;
  }
) => Promise<CommandRunResult>;

const defaultCommandRunner: CommandRunner = async (command, args, options) => {
  let stdout = "";
  let stderr = "";
  const child = spawn(command, [...args], {
    cwd: options.cwd,
    env: options.env === undefined ? process.env : { ...options.env },
    stdio: ["ignore", "pipe", "pipe"],
  });
  const timer =
    options.timeoutMs === undefined
      ? undefined
      : setTimeout(() => {
          child.kill("SIGKILL");
        }, options.timeoutMs);
  // A spawn failure (ENOENT) emits `error` and then `close`, so waiting for
  // `close` alone settles both paths; the error message lands in stderr.
  child.on("error", (error) => {
    stderr = `${stderr}${error.message}`;
  });
  child.stdout.on("data", (chunk: Buffer) => {
    stdout += chunk.toString("utf-8");
  });
  child.stderr.on("data", (chunk: Buffer) => {
    stderr += chunk.toString("utf-8");
  });
  const [closedWith] = (await once(child, "close")) as [
    number | null,
    ...unknown[],
  ];
  if (timer !== undefined) {
    clearTimeout(timer);
  }
  return { code: closedWith ?? 1, stderr, stdout };
};

/** Resolves the launched command inside an extracted binary archive. */
const resolveBinaryCmd = (
  installDir: string,
  target: RegistryBinaryTarget,
  harnessId: string
): string => {
  if (target.cmd.length > 0) {
    const cmdPath = path.resolve(installDir, target.cmd);
    if (fs.existsSync(cmdPath)) {
      return cmdPath;
    }
  }
  const base = target.cmd.replace(/^\.\//u, "").replace(/\.exe$/iu, "");
  const found = findExecutableIn(installDir, [
    ...(base.length > 0 ? [base] : []),
    target.target,
    harnessId,
  ]);
  if (found === null) {
    throw new Error(
      `no executable found in the downloaded archive for ${harnessId}`
    );
  }
  return found;
};

export interface HarnessInstallerOptions {
  /** Root directory for managed harness installs, cache, and tools. */
  readonly harnessesRoot: string;
  readonly registryUrl?: string | undefined;
  readonly fetchFn?: typeof fetch | undefined;
  readonly commandRunner?: CommandRunner | undefined;
  /** Standalone `uv` bootstrap URL for the install platform. */
  readonly uvBootstrapUrlForPlatform?:
    | ((platform: HarnessInstallerPlatform) => string)
    | undefined;
  /** Expected SHA-256 of the bootstrap archive; verified when provided. */
  readonly uvBootstrapChecksum?: string | null | undefined;
  readonly platform?: HarnessInstallerPlatform | undefined;
  readonly now?: (() => number) | undefined;
}

interface RegistryBinaryTarget {
  readonly target: string;
  readonly archive: string;
  readonly cmd: string;
  readonly args: readonly string[];
  readonly sha256: string | null;
}

type RegistryDistribution =
  | {
      readonly kind: "binary";
      readonly target: RegistryBinaryTarget;
    }
  | {
      readonly kind: "npx";
      readonly pkg: string;
      readonly args: readonly string[];
    }
  | {
      readonly kind: "uvx";
      readonly pkg: string;
      readonly args: readonly string[];
    };

interface RegistryAgentEntry {
  readonly dto: AcpRegistryAgentDto;
  /** Distribution usable on this platform, in `binary -> npx -> uvx` order. */
  readonly distribution: RegistryDistribution | null;
}

interface RegistrySnapshot {
  readonly agents: readonly RegistryAgentEntry[];
  readonly fetchedAt: number;
}

const asRecord = (value: unknown): Record<string, unknown> =>
  typeof value === "object" && value !== null
    ? (value as Record<string, unknown>)
    : {};

const readOptionalString = (
  record: Record<string, unknown>,
  key: string
): string | null => {
  const value = record[key];
  return typeof value === "string" && value.length > 0 ? value : null;
};

const readStringArray = (value: unknown): readonly string[] =>
  Array.isArray(value)
    ? value.filter((entry): entry is string => typeof entry === "string")
    : [];

/** `@scope/pkg@1.2.3` -> `{ name: "@scope/pkg", version: "1.2.3" }`. */
export const splitPackageSpec = (
  pkg: string
): { readonly name: string; readonly version: string | null } => {
  const atIndex = pkg.lastIndexOf("@");
  return atIndex > 0
    ? { name: pkg.slice(0, atIndex), version: pkg.slice(atIndex + 1) }
    : { name: pkg, version: null };
};

const parseBinaryTarget = (
  target: string,
  raw: unknown
): RegistryBinaryTarget | null => {
  const record = asRecord(raw);
  const archive = readOptionalString(record, "archive");
  if (archive === null) {
    return null;
  }
  const cmd = readOptionalString(record, "cmd");
  const sha256 = readOptionalString(record, "sha256");
  return {
    archive,
    args: readStringArray(record.args),
    cmd: cmd ?? "",
    sha256,
    target,
  };
};

/** Resolves the per-platform distribution preference: `binary -> npx -> uvx`. */
const resolveUsableDistribution = (
  binaryTarget: RegistryBinaryTarget | null,
  npx: { readonly args: readonly string[]; readonly pkg: string } | null,
  uvx: { readonly args: readonly string[]; readonly pkg: string } | null
): RegistryDistribution | null => {
  if (binaryTarget !== null) {
    return { kind: "binary", target: binaryTarget };
  }
  if (npx !== null) {
    return { args: npx.args, kind: "npx", pkg: npx.pkg };
  }
  if (uvx !== null) {
    return { args: uvx.args, kind: "uvx", pkg: uvx.pkg };
  }
  return null;
};

/** Raw distribution kind for the DTO, ignoring platform support. */
const rawDistributionKind = (
  binaryTargetCount: number,
  npxPkg: string | null,
  uvxPkg: string | null
): AcpRegistryAgentDto["distribution"] => {
  if (binaryTargetCount > 0) {
    return "binary";
  }
  if (npxPkg !== null) {
    return "npx";
  }
  if (uvxPkg !== null) {
    return "uvx";
  }
  return "binary";
};

/**
 * Parses a raw ACP Registry `registry.json` snapshot
 * (`{ agents: [{ id, name, version, description, distribution }] }`) into
 * queryable entries, resolving the per-platform distribution preference.
 */
export const parseAcpRegistrySnapshot = (
  raw: unknown,
  platform: HarnessInstallerPlatform
): readonly RegistryAgentEntry[] => {
  const rawAgents = asRecord(raw).agents;
  if (!Array.isArray(rawAgents)) {
    return [];
  }
  const entries: RegistryAgentEntry[] = [];
  const target = platformTargetFor(platform);
  for (const rawAgent of rawAgents) {
    const agent = asRecord(rawAgent);
    const id = readOptionalString(agent, "id");
    if (id === null) {
      continue;
    }
    const name = readOptionalString(agent, "name") ?? id;
    const version = readOptionalString(agent, "version") ?? "0.0.0";
    const distributionRecord = asRecord(agent.distribution);
    const binaryTargets = asRecord(distributionRecord.binary);
    const rawNpx = asRecord(distributionRecord.npx);
    const rawUvx = asRecord(distributionRecord.uvx);
    const npxPkg = readOptionalString(rawNpx, "package");
    const uvxPkg = readOptionalString(rawUvx, "package");
    const binaryTarget = parseBinaryTarget(target, binaryTargets[target]);
    const usable = resolveUsableDistribution(
      binaryTarget,
      npxPkg === null
        ? null
        : { args: readStringArray(rawNpx.args), pkg: npxPkg },
      uvxPkg === null
        ? null
        : { args: readStringArray(rawUvx.args), pkg: uvxPkg }
    );
    const dtoDistribution = rawDistributionKind(
      Object.keys(binaryTargets).length,
      npxPkg,
      uvxPkg
    );
    entries.push({
      distribution: usable,
      dto: {
        description: readOptionalString(agent, "description") ?? "",
        distribution: dtoDistribution,
        icon: readOptionalString(agent, "icon"),
        id,
        installState: "not_installed",
        name,
        registered: false,
        repository: readOptionalString(agent, "repository"),
        verified: isVerifiedRegistryAgent(id),
        version,
        website: readOptionalString(agent, "website"),
      },
    });
  }
  return entries;
};

const sha256Hex = (bytes: Buffer): string =>
  createHash("sha256").update(bytes).digest("hex");

const isInside = (root: string, candidate: string): boolean =>
  candidate === root || candidate.startsWith(`${root}${path.sep}`);

/**
 * Resolves one archive entry against the extraction root, rejecting
 * `..` segments, absolute paths, and anything escaping the root.
 */
const safeEntryPath = (destDir: string, entryName: string): string => {
  const normalized = path.normalize(entryName);
  if (
    entryName.length === 0 ||
    path.isAbsolute(normalized) ||
    normalized
      .split(/[\\/]/u)
      .some((segment) => segment === ".." || segment.length === 0)
  ) {
    throw new Error(`unsafe archive path: ${entryName}`);
  }
  const target = path.resolve(destDir, normalized);
  if (!isInside(destDir, target)) {
    throw new Error(`archive path escapes the install dir: ${entryName}`);
  }
  return target;
};

const writeSymlinkEntry = (
  destDir: string,
  entryName: string,
  linkname: string
): void => {
  if (path.isAbsolute(linkname)) {
    throw new Error(`unsafe absolute symlink in archive: ${entryName}`);
  }
  const target = safeEntryPath(destDir, entryName);
  const resolved = path.resolve(path.dirname(target), linkname);
  if (!isInside(destDir, resolved)) {
    throw new Error(
      `symlink escapes the install dir: ${entryName} -> ${linkname}`
    );
  }
  fs.mkdirSync(path.dirname(target), { recursive: true });
  fs.symlinkSync(linkname, target);
};

const readOctal = (block: Buffer, offset: number, length: number): number => {
  const text = block
    .toString("utf-8", offset, offset + length)
    .replaceAll(/[\0 ]/gu, "");
  if (text.length === 0) {
    return 0;
  }
  const parsed = Number.parseInt(text, 8);
  return Number.isNaN(parsed) ? 0 : parsed;
};

const readTarString = (block: Buffer, offset: number, length: number): string =>
  block
    .toString("utf-8", offset, offset + length)
    .replace(/\0.*$/u, "")
    .trim();

/** One octal digit of a tar mode, without bitwise operators. */
const octalDigit = (mode: number, digit: number): number =>
  Math.trunc(mode / 8 ** digit) % 8;

/** Permission bits of a tar mode (setuid/setgid/sticky dropped). */
const permissionBits = (mode: number): number =>
  octalDigit(mode, 2) * 64 + octalDigit(mode, 1) * 8 + octalDigit(mode, 0);

/** True when any of the three execute bits is set. */
const hasExecuteBit = (mode: number): boolean =>
  octalDigit(mode, 0) % 2 === 1 ||
  octalDigit(mode, 1) % 2 === 1 ||
  octalDigit(mode, 2) % 2 === 1;

const isGzipMember = (bytes: Buffer): boolean =>
  bytes.length > 2 && bytes[0] === 0x1f && bytes[1] === 0x8b;

/** Extracts a (optionally gzipped) tar archive, rejecting unsafe entries. */
export const extractTarArchive = (bytes: Buffer, destDir: string): void => {
  const data = isGzipMember(bytes) ? gunzipSync(bytes) : bytes;
  let offset = 0;
  while (offset + 512 <= data.length) {
    const header = data.subarray(offset, offset + 512);
    if (header.every((byte) => byte === 0)) {
      break;
    }
    const name = readTarString(header, 0, 100);
    const prefix = readTarString(header, 345, 155);
    const fullName = prefix.length > 0 ? `${prefix}/${name}` : name;
    const size = readOctal(header, 124, 12);
    const mode = readOctal(header, 100, 8);
    const typeflag = String.fromCodePoint(header[156] ?? 0);
    const linkname = readTarString(header, 157, 100);
    const contentStart = offset + 512;
    offset = contentStart + Math.ceil(size / 512) * 512;
    if (fullName.length === 0) {
      continue;
    }
    if (typeflag === "5") {
      fs.mkdirSync(safeEntryPath(destDir, `${fullName}/`), { recursive: true });
      continue;
    }
    if (typeflag === "2") {
      writeSymlinkEntry(destDir, fullName, linkname);
      continue;
    }
    if (typeflag !== "0" && typeflag !== "\0") {
      continue;
    }
    const target = safeEntryPath(destDir, fullName);
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, data.subarray(contentStart, contentStart + size));
    if (hasExecuteBit(mode)) {
      fs.chmodSync(target, permissionBits(mode));
    }
  }
};

const ZIP_EOCD_SIGNATURE = 0x06_05_4b_50;
const ZIP_CENTRAL_SIGNATURE = 0x02_01_4b_50;
const ZIP_LOCAL_SIGNATURE = 0x04_03_4b_50;

/** Extracts a zip archive (stored + deflate entries), rejecting unsafe paths. */
export const extractZipArchive = (bytes: Buffer, destDir: string): void => {
  let eocd = -1;
  const eocdFloor = Math.max(0, bytes.length - 22 - 65_536);
  for (let index = bytes.length - 22; index >= eocdFloor; index -= 1) {
    if (bytes.readUInt32LE(index) === ZIP_EOCD_SIGNATURE) {
      eocd = index;
      break;
    }
  }
  if (eocd < 0) {
    throw new Error("invalid zip archive: missing end of central directory");
  }
  const entryCount = bytes.readUInt16LE(eocd + 10);
  let offset = bytes.readUInt32LE(eocd + 16);
  for (let index = 0; index < entryCount; index += 1) {
    if (
      offset + 46 > bytes.length ||
      bytes.readUInt32LE(offset) !== ZIP_CENTRAL_SIGNATURE
    ) {
      throw new Error("invalid zip archive: corrupt central directory");
    }
    const method = bytes.readUInt16LE(offset + 10);
    const compressedSize = bytes.readUInt32LE(offset + 20);
    const nameLength = bytes.readUInt16LE(offset + 28);
    const extraLength = bytes.readUInt16LE(offset + 30);
    const commentLength = bytes.readUInt16LE(offset + 32);
    const localOffset = bytes.readUInt32LE(offset + 42);
    const name = bytes.toString("utf-8", offset + 46, offset + 46 + nameLength);
    offset = offset + 46 + nameLength + extraLength + commentLength;
    if (name.endsWith("/")) {
      fs.mkdirSync(safeEntryPath(destDir, name), { recursive: true });
      continue;
    }
    if (
      localOffset + 30 > bytes.length ||
      bytes.readUInt32LE(localOffset) !== ZIP_LOCAL_SIGNATURE
    ) {
      throw new Error(`invalid zip archive: bad local header for ${name}`);
    }
    const localNameLength = bytes.readUInt16LE(localOffset + 26);
    const localExtraLength = bytes.readUInt16LE(localOffset + 28);
    const dataStart = localOffset + 30 + localNameLength + localExtraLength;
    if (dataStart + compressedSize > bytes.length) {
      throw new Error(`invalid zip archive: truncated entry ${name}`);
    }
    const raw = bytes.subarray(dataStart, dataStart + compressedSize);
    if (method !== 0 && method !== 8) {
      throw new Error(`unsupported zip compression method for ${name}`);
    }
    const content = method === 0 ? Buffer.from(raw) : inflateRawSync(raw);
    const target = safeEntryPath(destDir, name);
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, content);
  }
};

const extractArchive = (bytes: Buffer, archiveUrl: string, destDir: string) => {
  const lower = archiveUrl.toLowerCase();
  if (lower.endsWith(".zip")) {
    extractZipArchive(bytes, destDir);
    return;
  }
  extractTarArchive(bytes, destDir);
};

interface InstallReceipt {
  readonly harnessId: string;
  readonly registryAgentId: string;
  readonly version: string;
  readonly distribution: AcpRegistryAgentDto["distribution"];
  readonly target: string | null;
  readonly binaryPath: string;
  readonly args: readonly string[];
  readonly installedAt: string;
}

interface CurrentPointer {
  readonly version: string;
}

interface InstallErrorEntry {
  readonly message: string;
  readonly at: string;
}

const readJsonFile = <T>(file: string): T | null => {
  try {
    return JSON.parse(fs.readFileSync(file, "utf-8")) as T;
  } catch {
    return null;
  }
};

const writeJsonFile = (file: string, value: unknown): void => {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, `${JSON.stringify(value, null, 2)}\n`);
};

/** Atomic JSON write (`tmp` + rename) so readers never see a partial file. */
const writeJsonFileAtomic = (file: string, value: unknown): void => {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const tmp = `${file}.tmp`;
  fs.writeFileSync(tmp, `${JSON.stringify(value, null, 2)}\n`);
  fs.renameSync(tmp, file);
};

const isExecutableFile = (candidate: string): boolean => {
  try {
    const stat = fs.statSync(candidate);
    if (!stat.isFile()) {
      return false;
    }
    fs.accessSync(candidate, fs.constants.X_OK);
    return true;
  } catch {
    return false;
  }
};

/** Notifies an install progress observer; a throw must never fail an install. */
const emitProgress = (
  onProgress: ((event: HarnessInstallProgress) => void) | undefined,
  event: HarnessInstallProgress
): void => {
  try {
    onProgress?.(event);
  } catch {
    // Deliberate: observer errors are not the installer's problem.
  }
};

/** Finds an executable inside an extracted archive, preferring `preferred`. */
const findExecutableIn = (
  dir: string,
  preferred: readonly string[]
): string | null => {
  const executables: string[] = [];
  const walk = (current: string, depth: number): void => {
    if (depth > 3) {
      return;
    }
    let entries: readonly fs.Dirent[];
    try {
      entries = fs.readdirSync(current, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const entryPath = path.join(current, entry.name);
      if (entry.isDirectory()) {
        walk(entryPath, depth + 1);
      } else if (entry.isFile() && isExecutableFile(entryPath)) {
        executables.push(entryPath);
      }
    }
  };
  walk(dir, 0);
  for (const name of preferred) {
    const match = executables.find(
      (candidate) => path.basename(candidate) === name
    );
    if (match !== undefined) {
      return match;
    }
  }
  const [sole] = executables;
  return executables.length === 1 ? (sole ?? null) : null;
};

/** Resolves the bin entry of an npx-installed package. */
const resolveNpxBinary = (installDir: string, pkgName: string): string => {
  const pkgDir = path.join(installDir, "node_modules", pkgName);
  const pkgJson = readJsonFile<{
    readonly bin?: unknown;
  }>(path.join(pkgDir, "package.json"));
  const base = pkgName.split("/").at(-1) ?? pkgName;
  const bin = pkgJson?.bin;
  let binRelative: unknown = null;
  if (typeof bin === "string") {
    binRelative = bin;
  } else if (typeof bin === "object" && bin !== null) {
    binRelative = asRecord(bin)[base] ?? Object.values(asRecord(bin))[0];
  }
  if (typeof binRelative === "string" && binRelative.length > 0) {
    const binPath = path.join(pkgDir, binRelative);
    if (fs.existsSync(binPath)) {
      return binPath;
    }
  }
  const dotBin = path.join(installDir, "node_modules", ".bin", base);
  if (isExecutableFile(dotBin)) {
    return fs.realpathSync(dotBin);
  }
  throw new Error(`no executable found for npx package ${pkgName}`);
};

/** Resolves the entry-point script of a `uv` venv install. */
const resolveUvxBinary = (venvDir: string, pkgName: string): string => {
  const binDir = path.join(venvDir, "bin");
  const base = pkgName.replaceAll(/[-_.]+/gu, "-").toLowerCase();
  const excluded = /pip|python|activate|wheel|uv\b/iu;
  let entries: readonly string[] = [];
  try {
    entries = fs.readdirSync(binDir);
  } catch {
    throw new Error(
      `no bin directory found in the uv environment for ${pkgName}`
    );
  }
  const executables = entries
    .map((name) => path.join(binDir, name))
    .filter(
      (candidate) =>
        !excluded.test(path.basename(candidate)) && isExecutableFile(candidate)
    );
  const match = executables.find(
    (candidate) => path.basename(candidate).toLowerCase() === base
  );
  const prefixMatch = executables.find((candidate) =>
    path.basename(candidate).toLowerCase().startsWith(base)
  );
  const chosen = match ?? prefixMatch ?? executables[0];
  if (chosen === undefined) {
    throw new Error(`no executable found for uvx package ${pkgName}`);
  }
  return chosen;
};

/**
 * Mutable per-installer state shared by the module-level helpers, so no
 * single function has to own the whole install lifecycle.
 */
interface InstallerContext {
  readonly root: string;
  readonly registryUrl: string;
  readonly fetchFn: typeof fetch;
  readonly commandRunner: CommandRunner;
  readonly platform: HarnessInstallerPlatform;
  readonly now: () => number;
  readonly uvBootstrapUrl: string;
  readonly uvBootstrapChecksum: string | null;
  /** In-memory registry cache (TTL-guarded, hydrated from disk lazily). */
  registryCache: RegistrySnapshot | null;
  /** Harness ids with an install currently in flight. */
  readonly installing: Set<string>;
  /** Serialized per-harness install chains. */
  readonly inFlight: Map<string, Promise<HarnessInstallResult>>;
}

const installerCacheFile = (ctx: InstallerContext): string =>
  path.join(ctx.root, CACHE_DIR_NAME, REGISTRY_CACHE_FILE);

const harnessDir = (root: string, harnessId: string): string =>
  path.join(root, harnessId);

const versionDir = (root: string, harnessId: string, version: string): string =>
  path.join(root, harnessId, version);

const currentFile = (root: string, harnessId: string): string =>
  path.join(harnessDir(root, harnessId), CURRENT_POINTER_FILE);

const receiptFile = (
  root: string,
  harnessId: string,
  version: string
): string =>
  path.join(versionDir(root, harnessId, version), INSTALL_COMPLETE_FILE);

const installErrorFile = (root: string, harnessId: string): string =>
  path.join(harnessDir(root, harnessId), INSTALL_ERROR_FILE);

const uvToolsDir = (root: string): string =>
  path.join(root, TOOLS_DIR_NAME, "uv");

const hydrateRegistryFromDisk = (
  ctx: InstallerContext
): RegistrySnapshot | null => {
  const cached = readJsonFile<{
    readonly fetchedAt?: unknown;
    readonly raw?: unknown;
  }>(installerCacheFile(ctx));
  if (cached === null || typeof cached.fetchedAt !== "number") {
    return null;
  }
  return {
    agents: parseAcpRegistrySnapshot(cached.raw, ctx.platform),
    fetchedAt: cached.fetchedAt,
  };
};

/**
 * Fetches the ACP Registry with a 5-minute TTL, persisting every successful
 * snapshot to disk; offline, the on-disk cache stays usable regardless of
 * age.
 */
const fetchRegistry = async (
  ctx: InstallerContext
): Promise<RegistrySnapshot | null> => {
  if (
    ctx.registryCache !== null &&
    ctx.now() - ctx.registryCache.fetchedAt < REGISTRY_CACHE_TTL_MS
  ) {
    return ctx.registryCache;
  }
  try {
    const response = await ctx.fetchFn(ctx.registryUrl);
    if (!response.ok) {
      throw new Error(`registry fetch failed: ${response.status}`);
    }
    const raw: unknown = JSON.parse(await response.text());
    const snapshot: RegistrySnapshot = {
      agents: parseAcpRegistrySnapshot(raw, ctx.platform),
      fetchedAt: ctx.now(),
    };
    ctx.registryCache = snapshot;
    writeJsonFileAtomic(installerCacheFile(ctx), {
      fetchedAt: snapshot.fetchedAt,
      raw,
    });
    return snapshot;
  } catch {
    // Offline fallback: the on-disk cache stays usable regardless of age.
    const disk = hydrateRegistryFromDisk(ctx);
    if (disk !== null) {
      ctx.registryCache = disk;
      return disk;
    }
    return ctx.registryCache;
  }
};

const registryEntry = async (
  ctx: InstallerContext,
  agentId: string
): Promise<RegistryAgentEntry | null> => {
  const registry = await fetchRegistry(ctx);
  const resolved = resolveRegistryAgentId(agentId);
  return registry?.agents.find((entry) => entry.dto.id === resolved) ?? null;
};

const registryInstallable = (
  ctx: InstallerContext,
  harnessId: string
): boolean => {
  if (ctx.registryCache === null) {
    ctx.registryCache = hydrateRegistryFromDisk(ctx);
  }
  if (ctx.registryCache === null) {
    return false;
  }
  const resolved = resolveRegistryAgentId(harnessId);
  return ctx.registryCache.agents.some(
    (entry) => entry.dto.id === resolved && entry.distribution !== null
  );
};

const readCurrentVersion = (root: string, harnessId: string): string | null => {
  const pointer = readJsonFile<CurrentPointer>(currentFile(root, harnessId));
  return typeof pointer?.version === "string" ? pointer.version : null;
};

const readReceipt = (
  root: string,
  harnessId: string,
  version: string | null
): InstallReceipt | null => {
  if (version === null) {
    return null;
  }
  const receipt = readJsonFile<InstallReceipt>(
    receiptFile(root, harnessId, version)
  );
  return typeof receipt?.binaryPath === "string" ? receipt : null;
};

const readInstallError = (root: string, harnessId: string): string | null => {
  const entry = readJsonFile<InstallErrorEntry>(
    installErrorFile(root, harnessId)
  );
  return typeof entry?.message === "string" ? entry.message : null;
};

/** Managed status from disk state; never spawns or fetches. */
const getManagedStatus = (
  ctx: InstallerContext,
  harnessId: string
): ManagedInstallStatus => {
  if (ctx.installing.has(harnessId)) {
    return {
      harnessId,
      installable: true,
      installError: null,
      installState: "installing",
      managedBinaryPath: null,
      managedVersion: null,
    };
  }
  const receipt = readReceipt(
    ctx.root,
    harnessId,
    readCurrentVersion(ctx.root, harnessId)
  );
  if (receipt !== null) {
    if (isExecutableFile(receipt.binaryPath)) {
      return {
        harnessId,
        installable: true,
        installError: null,
        installState: "installed",
        managedBinaryPath: receipt.binaryPath,
        managedVersion: receipt.version,
      };
    }
    return {
      harnessId,
      installable: true,
      installError: "managed binary is missing; reinstall the harness",
      installState: "failed",
      managedBinaryPath: null,
      managedVersion: null,
    };
  }
  const installable = registryInstallable(ctx, harnessId);
  const installError = readInstallError(ctx.root, harnessId);
  if (installError !== null) {
    return {
      harnessId,
      installable,
      installError,
      installState: "failed",
      managedBinaryPath: null,
      managedVersion: null,
    };
  }
  return {
    harnessId,
    installable,
    installError: null,
    installState: installable ? "not_installed" : "not_applicable",
    managedBinaryPath: null,
    managedVersion: null,
  };
};

const getManagedBinaryPath = (
  ctx: InstallerContext,
  harnessId: string
): string | null => {
  const status = getManagedStatus(ctx, harnessId);
  return status.installState === "installed" ? status.managedBinaryPath : null;
};

/**
 * Install state of a registry agent, including installs recorded under a
 * Sakti alias (e.g. the builtin `vibe-acp` harness installing `mistral-vibe`).
 */
const agentInstallState = (
  ctx: InstallerContext,
  agentId: string
): HarnessInstallState => {
  const own = getManagedStatus(ctx, agentId);
  if (own.installState === "installed" || own.installState === "installing") {
    return own.installState;
  }
  const verified = verifiedRegistryAgent(agentId);
  if (verified === null) {
    return own.installState;
  }
  for (const alias of [verified.registryAgentId, ...verified.aliases]) {
    if (alias === agentId) {
      continue;
    }
    const aliasStatus = getManagedStatus(ctx, alias);
    const receipt = readReceipt(
      ctx.root,
      alias,
      readCurrentVersion(ctx.root, alias)
    );
    if (
      aliasStatus.installState === "installed" &&
      receipt !== null &&
      resolveRegistryAgentId(receipt.registryAgentId) ===
        resolveRegistryAgentId(agentId)
    ) {
      return "installed";
    }
  }
  return own.installState;
};

const downloadBytes = async (
  ctx: InstallerContext,
  url: string
): Promise<Buffer> => {
  const response = await ctx.fetchFn(url);
  if (!response.ok) {
    throw new Error(`download failed: ${url} (HTTP ${response.status})`);
  }
  return Buffer.from(await response.arrayBuffer());
};

interface UvBootstrap {
  readonly uvPath: string;
}

/**
 * Ensures a working `uv`: the host install first, then a previously
 * bootstrapped standalone binary, and only then a fresh SHA-256-verified
 * download of the Astral standalone build under `<root>/_tools/uv/`.
 */
const ensureUv = async (ctx: InstallerContext): Promise<UvBootstrap> => {
  const host = await ctx.commandRunner("uv", ["--version"], {
    timeoutMs: UV_CHECK_TIMEOUT_MS,
  });
  if (host.code === 0) {
    return { uvPath: "uv" };
  }
  const toolsDir = uvToolsDir(ctx.root);
  const index = readJsonFile<{
    readonly entryPath?: unknown;
    readonly versionDir?: unknown;
  }>(path.join(toolsDir, "uv-index.json"));
  if (
    typeof index?.entryPath === "string" &&
    typeof index.versionDir === "string"
  ) {
    const uvPath = path.join(toolsDir, index.versionDir, index.entryPath);
    if (isExecutableFile(uvPath)) {
      return { uvPath };
    }
  }
  const bytes = await downloadBytes(ctx, ctx.uvBootstrapUrl);
  const checksum = sha256Hex(bytes);
  const expected = ctx.uvBootstrapChecksum;
  if (expected !== null && expected !== checksum) {
    throw new Error(
      `uv bootstrap checksum mismatch: expected ${expected}, got ${checksum}`
    );
  }
  const installDir = path.join(toolsDir, checksum.slice(0, 12));
  fs.rmSync(installDir, { force: true, recursive: true });
  fs.mkdirSync(installDir, { recursive: true });
  extractArchive(bytes, ctx.uvBootstrapUrl, installDir);
  const uvEntry = findExecutableIn(installDir, ["uv", "uv.exe"]);
  if (uvEntry === null) {
    throw new Error("no uv executable found in the bootstrap archive");
  }
  fs.chmodSync(uvEntry, 0o755);
  writeJsonFile(path.join(toolsDir, "uv-index.json"), {
    entryPath: path.relative(installDir, uvEntry),
    versionDir: path.basename(installDir),
  });
  return { uvPath: uvEntry };
};

interface InstalledDistribution {
  readonly binaryPath: string;
  readonly receipt: InstallReceipt;
}

const installBinaryDistribution = async (
  ctx: InstallerContext,
  spec: RegisteredProviderSpec,
  registryAgentId: string,
  target: RegistryBinaryTarget,
  version: string
): Promise<InstalledDistribution> => {
  const installDir = path.join(
    versionDir(ctx.root, spec.id, version),
    target.target
  );
  fs.rmSync(installDir, { force: true, recursive: true });
  fs.mkdirSync(installDir, { recursive: true });
  const bytes = await downloadBytes(ctx, target.archive);
  const checksum = sha256Hex(bytes);
  if (target.sha256 !== null && target.sha256.toLowerCase() !== checksum) {
    throw new Error(
      `checksum mismatch for ${target.archive}: expected ${target.sha256}, got ${checksum}`
    );
  }
  extractArchive(bytes, target.archive, installDir);
  const binaryPath = resolveBinaryCmd(installDir, target, spec.id);
  fs.chmodSync(binaryPath, 0o755);
  if (!isExecutableFile(binaryPath)) {
    throw new Error(`downloaded binary is not executable: ${binaryPath}`);
  }
  return {
    binaryPath,
    receipt: {
      args: [...target.args],
      binaryPath,
      distribution: "binary",
      harnessId: spec.id,
      installedAt: new Date().toISOString(),
      registryAgentId,
      target: target.target,
      version,
    },
  };
};

/** Isolated `npm install --prefix <root>/<id>/<version>/npm --no-save`. */
const installNpxDistribution = async (
  ctx: InstallerContext,
  spec: RegisteredProviderSpec,
  registryAgentId: string,
  pkg: string,
  args: readonly string[],
  version: string
): Promise<InstalledDistribution> => {
  const installDir = path.join(versionDir(ctx.root, spec.id, version), "npm");
  fs.rmSync(installDir, { force: true, recursive: true });
  fs.mkdirSync(installDir, { recursive: true });
  const { name, version: pinned } = splitPackageSpec(pkg);
  const npmSpec = pinned === null ? `${name}@${version}` : pkg;
  const result = await ctx.commandRunner(
    "npm",
    ["install", "--prefix", installDir, "--no-save", npmSpec],
    { timeoutMs: COMMAND_TIMEOUT_MS }
  );
  if (result.code !== 0) {
    const stderrTail = result.stderr.trim().split("\n").slice(-3).join(" | ");
    throw new Error(
      `npm install failed for ${npmSpec}: ${stderrTail.length > 0 ? stderrTail : `exit ${result.code}`}`
    );
  }
  const binaryPath = resolveNpxBinary(installDir, name);
  fs.chmodSync(binaryPath, 0o755);
  return {
    binaryPath,
    receipt: {
      args: [...args],
      binaryPath,
      distribution: "npx",
      harnessId: spec.id,
      installedAt: new Date().toISOString(),
      registryAgentId,
      target: null,
      version,
    },
  };
};

/** Isolated `uv` venv install under `<root>/<id>/<version>/python`. */
const installUvxDistribution = async (
  ctx: InstallerContext,
  spec: RegisteredProviderSpec,
  registryAgentId: string,
  pkg: string,
  args: readonly string[],
  version: string
): Promise<InstalledDistribution> => {
  const pythonDir = path.join(versionDir(ctx.root, spec.id, version), "python");
  const venvDir = path.join(pythonDir, ".venv");
  fs.rmSync(pythonDir, { force: true, recursive: true });
  fs.mkdirSync(pythonDir, { recursive: true });
  const { uvPath } = await ensureUv(ctx);
  const venv = await ctx.commandRunner(uvPath, ["venv", venvDir], {
    timeoutMs: COMMAND_TIMEOUT_MS,
  });
  if (venv.code !== 0) {
    throw new Error(`uv venv failed: ${venv.stderr.trim()}`);
  }
  const pin = pkg.includes("==") ? pkg : `${pkg}==${version}`;
  const pip = await ctx.commandRunner(
    uvPath,
    ["pip", "install", "--python", path.join(venvDir, "bin", "python"), pin],
    { timeoutMs: COMMAND_TIMEOUT_MS }
  );
  if (pip.code !== 0) {
    throw new Error(`uv pip install failed for ${pin}: ${pip.stderr.trim()}`);
  }
  const binaryPath = resolveUvxBinary(venvDir, splitPackageSpec(pkg).name);
  fs.chmodSync(binaryPath, 0o755);
  return {
    binaryPath,
    receipt: {
      args: [...args],
      binaryPath,
      distribution: "uvx",
      harnessId: spec.id,
      installedAt: new Date().toISOString(),
      registryAgentId,
      target: null,
      version,
    },
  };
};

/** Installs one resolved distribution in `binary -> npx -> uvx` preference. */
const installDistribution = (
  ctx: InstallerContext,
  spec: RegisteredProviderSpec,
  registryAgentId: string,
  distribution: RegistryDistribution,
  version: string
): Promise<InstalledDistribution> => {
  switch (distribution.kind) {
    case "binary": {
      return installBinaryDistribution(
        ctx,
        spec,
        registryAgentId,
        distribution.target,
        version
      );
    }
    case "npx": {
      return installNpxDistribution(
        ctx,
        spec,
        registryAgentId,
        distribution.pkg,
        distribution.args,
        version
      );
    }
    default: {
      return installUvxDistribution(
        ctx,
        spec,
        registryAgentId,
        distribution.pkg,
        distribution.args,
        version
      );
    }
  }
};

/** Writes the failure receipt and maps it onto a failed install result. */
const failInstall = (
  ctx: InstallerContext,
  spec: RegisteredProviderSpec,
  onProgress: ((event: HarnessInstallProgress) => void) | undefined,
  error: string
): HarnessInstallResult => {
  writeJsonFile(installErrorFile(ctx.root, spec.id), {
    at: new Date().toISOString(),
    message: error,
  });
  emitProgress(onProgress, {
    error,
    harnessId: spec.id,
    installState: "failed",
  });
  return {
    error,
    ok: false,
    status: {
      harnessId: spec.id,
      installable: registryInstallable(ctx, spec.id),
      installError: error,
      installState: "failed",
      managedBinaryPath: null,
      managedVersion: null,
    },
  };
};

const performInstall = async (
  ctx: InstallerContext,
  spec: RegisteredProviderSpec,
  onProgress: ((event: HarnessInstallProgress) => void) | undefined
): Promise<HarnessInstallResult> => {
  ctx.installing.add(spec.id);
  emitProgress(onProgress, {
    harnessId: spec.id,
    installState: "installing",
  });
  try {
    const registry = await fetchRegistry(ctx);
    if (registry === null) {
      return failInstall(
        ctx,
        spec,
        onProgress,
        "ACP registry is unavailable (offline and no cached registry)"
      );
    }
    const registryAgentId = resolveRegistryAgentId(
      spec.registryAgentId ?? spec.id
    );
    const entry =
      registry.agents.find((agent) => agent.dto.id === registryAgentId) ?? null;
    if (entry === null) {
      return failInstall(
        ctx,
        spec,
        onProgress,
        `agent ${registryAgentId} not found in the ACP registry`
      );
    }
    const { distribution } = entry;
    if (distribution === null) {
      return failInstall(
        ctx,
        spec,
        onProgress,
        `${registryAgentId} has no supported distribution for ${platformTargetFor(ctx.platform)}`
      );
    }
    const { version } = entry.dto;
    const installed = await installDistribution(
      ctx,
      spec,
      registryAgentId,
      distribution,
      version
    );
    writeJsonFile(receiptFile(ctx.root, spec.id, version), installed.receipt);
    writeJsonFileAtomic(currentFile(ctx.root, spec.id), { version });
    fs.rmSync(installErrorFile(ctx.root, spec.id), { force: true });
    // The in-flight marker must drop before the status snapshot, so the
    // reported state is `installed` rather than `installing`.
    ctx.installing.delete(spec.id);
    const status = getManagedStatus(ctx, spec.id);
    emitProgress(onProgress, {
      harnessId: spec.id,
      installState: "installed",
      managedVersion: version,
    });
    return { ok: true, status };
  } catch (error) {
    return failInstall(
      ctx,
      spec,
      onProgress,
      error instanceof Error ? error.message : "managed install failed"
    );
  } finally {
    ctx.installing.delete(spec.id);
  }
};

/**
 * Runs one install, queued behind any in-flight install for the same
 * harness; the previous result is irrelevant because each install re-reads
 * its state from disk.
 */
const installQueued = (
  ctx: InstallerContext,
  spec: RegisteredProviderSpec,
  onProgress: ((event: HarnessInstallProgress) => void) | undefined
): Effect.Effect<HarnessInstallResult, never> => {
  const previous = ctx.inFlight.get(spec.id) ?? Promise.resolve();
  const runInstall = (): Promise<HarnessInstallResult> =>
    performInstall(ctx, spec, onProgress);
  const chained = previous.catch(() => runInstall()).then(runInstall);
  ctx.inFlight.set(spec.id, chained);
  void chained.finally(() => {
    if (ctx.inFlight.get(spec.id) === chained) {
      ctx.inFlight.delete(spec.id);
    }
  });
  return Effect.promise(() => chained);
};

/**
 * Creates the managed harness installer. Installs never run automatically;
 * they only happen through explicit `install(spec)` calls.
 */
export const createHarnessInstaller = (
  options: HarnessInstallerOptions
): HarnessInstaller => {
  const ctx: InstallerContext = {
    commandRunner: options.commandRunner ?? defaultCommandRunner,
    fetchFn: options.fetchFn ?? fetch,
    inFlight: new Map<string, Promise<HarnessInstallResult>>(),
    installing: new Set<string>(),
    now: options.now ?? Date.now,
    platform: options.platform ?? defaultPlatform(),
    registryCache: null,
    registryUrl: options.registryUrl ?? DEFAULT_ACP_REGISTRY_URL,
    root: options.harnessesRoot,
    uvBootstrapChecksum: options.uvBootstrapChecksum ?? null,
    uvBootstrapUrl:
      options.uvBootstrapUrlForPlatform?.(
        options.platform ?? defaultPlatform()
      ) ??
      `https://github.com/astral-sh/uv/releases/latest/download/uv-${astralUvTargetFor(options.platform ?? defaultPlatform())}.tar.gz`,
  };
  return {
    getManagedBinaryPath: (harnessId) => getManagedBinaryPath(ctx, harnessId),
    getManagedStatus: (harnessId) => getManagedStatus(ctx, harnessId),
    install: (spec, onProgress) => installQueued(ctx, spec, onProgress),
    searchRegistry: (query, registeredIds) =>
      Effect.promise(async () => {
        const registry = await fetchRegistry(ctx);
        if (registry === null) {
          return [];
        }
        const needle = query?.trim().toLowerCase() ?? "";
        return registry.agents
          .filter((entry) => entry.distribution !== null)
          .filter(
            (entry) =>
              needle.length === 0 ||
              entry.dto.id.toLowerCase().includes(needle) ||
              entry.dto.name.toLowerCase().includes(needle) ||
              entry.dto.description.toLowerCase().includes(needle)
          )
          .map((entry) => ({
            ...entry.dto,
            installState: agentInstallState(ctx, entry.dto.id),
            registered: registeredIds?.has(entry.dto.id) ?? false,
          }));
      }),
    getRegistryAgent: (agentId) =>
      Effect.promise(async () => {
        const entry = await registryEntry(ctx, agentId);
        if (entry === null) {
          return null;
        }
        return {
          ...entry.dto,
          installState: agentInstallState(ctx, entry.dto.id),
        };
      }),
    uninstall: (harnessId) =>
      Effect.sync(() => {
        fs.rmSync(harnessDir(ctx.root, harnessId), {
          force: true,
          recursive: true,
        });
        const installable = registryInstallable(ctx, harnessId);
        return {
          harnessId,
          installable,
          installError: null,
          installState: installable ? "not_installed" : "not_applicable",
          managedBinaryPath: null,
          managedVersion: null,
        };
      }),
  };
};
