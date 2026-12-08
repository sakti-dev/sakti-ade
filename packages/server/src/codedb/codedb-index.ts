import type { ChildProcess } from "node:child_process";
import { spawn } from "node:child_process";
import { once } from "node:events";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import type { CodedbEnvironment } from "./codedb-bundle.ts";
import {
  codedbAutoInstallEnabled,
  resolveCodedbBinary,
} from "./codedb-bundle.ts";

/**
 * Hierarchical CoW seeding of `codedb`'s per-directory index, mirroring
 * `codegraff`'s `codedb_health.zig` / `agent_worktree.zig`:
 *
 * - `codedb` keys every checkout by `Wyhash(0, realpath(cwd))` under
 *   `~/.codedb/projects/<16 hex>/`, so a git worktree at a different path is a
 *   different index.
 * - Warming the project index on open and CoW-cloning it **Main → Mission** and
 *   **Mission → Work Slice** means a fanned-out Worker inherits the whole
 *   repository index — plus the frozen contract interfaces — in milliseconds
 *   instead of re-scanning the tree.
 *
 * The project directory is opaque: only `project.txt` (rewritten to the clone's
 * canonical cwd) and `cli-daemon.lock` (dropped, it belongs to one process) are
 * touched. `codedb.snapshot` is never parsed.
 *
 * Every helper is best-effort and fails open: an absent `codedb`, an unwritable
 * `~/.codedb`, or a filesystem without reflinks leaves the agent exactly where
 * it would have been without this module.
 */

/* eslint-disable no-bitwise -- Wyhash is a 64-bit bit-mixing function. */

const CODEDB_SNAPSHOT_NAME = "codedb.snapshot";
const CODEDB_PROJECT_FILE = "project.txt";
const CODEDB_LOCK_FILE = "cli-daemon.lock";
const CODEDB_HOME_DIR = ".codedb";
const CODEDB_PROJECTS_DIR = "projects";
const PROJECT_HASH_HEX_LENGTH = 16;
const U64_MASK = 0xff_ff_ff_ff_ff_ff_ff_ffn;
const U64_SHIFT = 64n;
const BYTE_BITS = 8n;
const WORD_BYTES = 8;
const SMALL_KEY_BYTES = 16;
const BLOCK_BYTES = 48;
const QUARTER_BLOCK_BYTES = 16;
const QUARTER_BYTES = 4;
const HALF_WORD_SHIFT = 32n;
const HEX_RADIX = 16;

/** Bound on one index build: a cold `codedb status`/`tree` on a big repo. */
export const CODEDB_INDEX_TIMEOUT_MS = 15_000;
/** Bound on one CoW directory clone (`--reflink=auto` is a few milliseconds). */
export const CODEDB_CLONE_TIMEOUT_MS = 30_000;

/** Seeding follows `SAKTI_CODEDB_AUTO_INSTALL`, which the test suite zeroes. */
const SEEDING_ENV = "SAKTI_CODEDB_AUTO_INSTALL";

const WYHASH_SECRET = [
  0xa0_76_1d_64_78_bd_64_2fn,
  0xe7_03_7e_d1_a0_b4_28_dbn,
  0x8e_bc_6a_f0_9c_88_c6_e3n,
  0x58_99_65_cc_75_37_4c_c3n,
] as const;

/** Where an ensure/clone/prune went, for diagnostics and tests. */
export type CodedbIndexEvent =
  | { readonly type: "ensured"; readonly cwd: string }
  | { readonly type: "cloned"; readonly from: string; readonly to: string }
  | { readonly type: "pruned"; readonly cwd: string }
  | { readonly type: "failed"; readonly message: string; readonly step: string };

export interface CodedbIndexOptions {
  /** Parent environment; defaults to `process.env`. */
  readonly environment?: CodedbEnvironment | undefined;
  /** Defaults to `os.homedir()`; the `~/.codedb` owner. */
  readonly homeDir?: string | undefined;
  /**
   * The `codedb` to spawn. `null` means "this machine has none"; leave it
   * unset to resolve `PATH` → managed → bundled through the provisioner.
   */
  readonly binaryPath?: string | null | undefined;
  /** Overrides `SAKTI_CODEDB_AUTO_INSTALL`, which enables seeding by default. */
  readonly enabled?: boolean | undefined;
  /** Cap on one `codedb` invocation; defaults to [`CODEDB_INDEX_TIMEOUT_MS`]. */
  readonly timeoutMs?: number | undefined;
  /** Cap on one CoW clone; defaults to [`CODEDB_CLONE_TIMEOUT_MS`]. */
  readonly cloneTimeoutMs?: number | undefined;
  /** Replaces the `<codedb> …` subprocess; `ok` is a zero exit status. */
  readonly runCodedb?:
    | ((args: readonly string[], timeoutMs: number) => Promise<boolean>)
    | undefined;
  readonly onEvent?: ((event: CodedbIndexEvent) => void) | undefined;
  /** Test seam for the directory copy; defaults to the platform CoW copy. */
  readonly copyDirectory?:
    | ((
        source: string,
        target: string,
        options: CodedbIndexOptions,
      ) => Promise<boolean>)
    | undefined;
}

const messageOf = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

const emit = (options: CodedbIndexOptions, event: CodedbIndexEvent): void => {
  if (options.onEvent !== undefined) {
    options.onEvent(event);
  }
};

const readWidth = (data: Uint8Array, offset: number, width: number): bigint => {
  let value = 0n;
  for (let index = width - 1; index >= 0; index -= 1) {
    value = (value << BYTE_BITS) | BigInt(data[offset + index] ?? 0);
  }
  return value;
};

/** `mum` from `std.hash.Wyhash`: the low and high halves of one multiply. */
const wyhashMum = (left: bigint, right: bigint): readonly [bigint, bigint] => {
  const product = (left & U64_MASK) * (right & U64_MASK);
  return [product & U64_MASK, (product >> U64_SHIFT) & U64_MASK];
};

/** `mix` from `std.hash.Wyhash`: `mum` folded back into one 64-bit word. */
const wyhashMix = (left: bigint, right: bigint): bigint => {
  const [low, high] = wyhashMum(left, right);
  return low ^ high;
};

/** `final2` of `std.hash.Wyhash`: the last fold over the accumulated state. */
const wyhashFinal = (
  a: bigint,
  b: bigint,
  state: bigint,
  length: number,
): bigint => {
  const [low, high] = wyhashMum(a ^ WYHASH_SECRET[1], b ^ state);
  return wyhashMix(
    low ^ WYHASH_SECRET[0] ^ BigInt(length),
    high ^ WYHASH_SECRET[1],
  );
};

/** The `len <= 16` key of `std.hash.Wyhash.hash`. */
const wyhashSmallKey = (
  input: Uint8Array,
  length: number,
): readonly [bigint, bigint] => {
  if (length >= QUARTER_BYTES) {
    const end = length - QUARTER_BYTES;
    const quarter = (length >> 3) << 2;
    return [
      (readWidth(input, 0, QUARTER_BYTES) << HALF_WORD_SHIFT) |
        readWidth(input, quarter, QUARTER_BYTES),
      (readWidth(input, end, QUARTER_BYTES) << HALF_WORD_SHIFT) |
        readWidth(input, end - quarter, QUARTER_BYTES),
    ];
  }
  if (length > 0) {
    return [
      (BigInt(input[0] ?? 0) << 16n) |
        (BigInt(input[length >> 1] ?? 0) << BYTE_BITS) |
        BigInt(input[length - 1] ?? 0),
      0n,
    ];
  }
  return [0n, 0n];
};

/**
 * Zig `std.hash.Wyhash.hash(seed, input)` — 64-bit Wyhash, byte for byte, which
 * is what `codedb` and `codegraff` key `~/.codedb/projects/<hash>/` by. Verified
 * against `lib/std/hash/wyhash.zig`'s own vectors and against the directory
 * names the real `codedb` binary creates.
 */
export const wyhash64 = (seed: bigint, input: Uint8Array): bigint => {
  const { length } = input;
  const seedState =
    (seed ^ wyhashMix(seed ^ WYHASH_SECRET[0], WYHASH_SECRET[1])) & U64_MASK;
  const state: [bigint, bigint, bigint] = [seedState, seedState, seedState];

  if (length <= SMALL_KEY_BYTES) {
    const [a, b] = wyhashSmallKey(input, length);
    return wyhashFinal(a, b, seedState, length);
  }

  let offset = 0;
  if (length >= BLOCK_BYTES) {
    while (offset + BLOCK_BYTES < length) {
      for (let word = 0; word < 3; word += 1) {
        const low = readWidth(
          input,
          offset + word * QUARTER_BLOCK_BYTES,
          WORD_BYTES,
        );
        const high = readWidth(
          input,
          offset + word * QUARTER_BLOCK_BYTES + WORD_BYTES,
          WORD_BYTES,
        );
        state[word] = wyhashMix(low ^ WYHASH_SECRET[word + 1], high ^ state[word]);
      }
      offset += BLOCK_BYTES;
    }
    state[0] = state[0] ^ state[1] ^ state[2];
  }
  const tail = input.subarray(offset);
  for (
    let index = 0;
    index + QUARTER_BLOCK_BYTES < tail.length;
    index += QUARTER_BLOCK_BYTES
  ) {
    state[0] = wyhashMix(
      readWidth(tail, index, WORD_BYTES) ^ WYHASH_SECRET[1],
      readWidth(tail, index + WORD_BYTES, WORD_BYTES) ^ state[0],
    );
  }
  return wyhashFinal(
    readWidth(input, length - QUARTER_BLOCK_BYTES, WORD_BYTES),
    readWidth(input, length - WORD_BYTES, WORD_BYTES),
    state[0],
    length,
  );
};

/* eslint-enable no-bitwise */

/** `realpath` when the path resolves, `path.resolve` when it does not yet. */
export const canonicalCodedbCwd = (cwd: string): string => {
  try {
    return fs.realpathSync(cwd);
  } catch {
    return path.resolve(cwd);
  }
};

/** The directory key `codedb` uses for `cwd`: 16 lowercase, zero-padded hex. */
export const codedbProjectHash = (cwd: string): string =>
  wyhash64(0n, Buffer.from(canonicalCodedbCwd(cwd)))
    .toString(HEX_RADIX)
    .padStart(PROJECT_HASH_HEX_LENGTH, "0");

/** `~/.codedb/projects/<Wyhash(0, canonical cwd) as 16 hex>/`. */
export const codedbIndexDir = (
  cwd: string,
  homeDir?: string | null | undefined,
): string =>
  path.join(
    homeDir ?? os.homedir(),
    CODEDB_HOME_DIR,
    CODEDB_PROJECTS_DIR,
    codedbProjectHash(cwd),
  );

const pathExists = (candidate: string): boolean => {
  try {
    fs.lstatSync(candidate);
    return true;
  } catch {
    return false;
  }
};

/** Whether `cwd` already has a built `codedb` index, local or in `~/.codedb`. */
export const codedbIndexPresent = (
  cwd: string,
  options: CodedbIndexOptions = {},
): boolean =>
  pathExists(path.join(canonicalCodedbCwd(cwd), CODEDB_SNAPSHOT_NAME)) ||
  pathExists(
    path.join(codedbIndexDir(cwd, options.homeDir), CODEDB_SNAPSHOT_NAME),
  );

/** Whether seeding may touch the disk at all (`SAKTI_CODEDB_AUTO_INSTALL=0` off). */
export const codedbIndexSeedingEnabled = (
  options: CodedbIndexOptions = {},
): boolean => {
  if (options.enabled !== undefined) {
    return options.enabled;
  }
  const environment = options.environment ?? process.env;
  if ((environment[SEEDING_ENV] ?? "").trim().toLowerCase() === "0") {
    return false;
  }
  return codedbAutoInstallEnabled({ environment });
};

/** The `codedb` to spawn: an injected path, else `PATH` → managed → bundled. */
const resolveBinary = (options: CodedbIndexOptions): string | null => {
  if (options.binaryPath !== undefined) {
    return options.binaryPath;
  }
  return (
    resolveCodedbBinary({
      environment: options.environment,
      homeDir: options.homeDir,
    })?.path ?? null
  );
};

/**
 * `codedb` writes under `$HOME/.codedb`, so the subprocess must see the same
 * home this module reads: the injected one in tests and unusual installs.
 */
const subprocessEnvironment = (
  options: CodedbIndexOptions,
): NodeJS.ProcessEnv => {
  const environment: NodeJS.ProcessEnv = { ...process.env };
  for (const [key, value] of Object.entries(options.environment ?? {})) {
    if (value !== undefined) {
      environment[key] = value;
    }
  }
  environment["HOME"] = options.homeDir ?? os.homedir();
  return environment;
};

/**
 * Runs one child process to completion, resolving `false` on a non-zero exit,
 * a spawn failure, or the timeout (which `SIGKILL`s it). Never rejects.
 */
const runProcess = async (
  command: string,
  args: readonly string[],
  timeoutMs: number,
  environment?: NodeJS.ProcessEnv | undefined,
): Promise<boolean> => {
  let child: ChildProcess;
  try {
    child = spawn(command, [...args], {
      ...(environment === undefined ? {} : { env: environment }),
      stdio: ["ignore", "ignore", "ignore"],
    });
  } catch {
    return false;
  }
  const timer = setTimeout(() => {
    child.kill("SIGKILL");
  }, timeoutMs);
  try {
    const [code, signal] = (await once(child, "exit")) as [
      number | null,
      string | null,
    ];
    return code === 0 && signal === null;
  } catch {
    return false;
  } finally {
    clearTimeout(timer);
  }
};

/**
 * Builds `cwd`'s index when it is missing: `status` is the cheap probe, and a
 * `tree` pass is what actually materialises `codedb.snapshot` in `~/.codedb`
 * (bare `status` never indexes). Never throws.
 */
const buildCodedbIndex = async (
  cwd: string,
  options: CodedbIndexOptions,
): Promise<boolean> => {
  const timeoutMs = options.timeoutMs ?? CODEDB_INDEX_TIMEOUT_MS;
  let run = options.runCodedb;
  if (run === undefined) {
    const binaryPath = resolveBinary(options);
    if (binaryPath === null) {
      return false;
    }
    const environment = subprocessEnvironment(options);
    run = (args: readonly string[], limit: number) =>
      runProcess(binaryPath, args, limit, environment);
  }
  const canonical = canonicalCodedbCwd(cwd);
  await run([canonical, "status"], timeoutMs);
  if (codedbIndexPresent(cwd, options)) {
    return true;
  }
  await run([canonical, "tree"], timeoutMs);
  return codedbIndexPresent(cwd, options);
};

/**
 * One index build per `~/.codedb` owner and checkout: concurrent Missions and
 * Workers share a single `codedb` process instead of racing on one snapshot.
 */
const buildsInFlight = new Map<string, Promise<boolean>>();

const buildKey = (cwd: string, options: CodedbIndexOptions): string =>
  `${options.homeDir ?? os.homedir()}\u0000${canonicalCodedbCwd(cwd)}`;

/**
 * Makes sure `cwd` has a `codedb` index, building one (single-flight, bounded)
 * when it does not. Resolves `true` only when a snapshot exists afterwards, and
 * never rejects, so callers can seed a Mission or Worker without guarding.
 * Disabled seeding still reports an index that is already on disk; it only
 * skips the build.
 */
export const ensureCodedbIndex = (
  cwd: string,
  options: CodedbIndexOptions = {},
): Promise<boolean> => {
  if (codedbIndexPresent(cwd, options)) {
    return Promise.resolve(true);
  }
  if (!codedbIndexSeedingEnabled(options)) {
    return Promise.resolve(false);
  }
  const key = buildKey(cwd, options);
  const inFlight = buildsInFlight.get(key);
  if (inFlight !== undefined) {
    return inFlight;
  }
  const run = (async (): Promise<boolean> => {
    try {
      const ready = await buildCodedbIndex(cwd, options);
      if (ready) {
        emit(options, { cwd, type: "ensured" });
      }
      return ready;
    } catch (error) {
      emit(options, {
        message: messageOf(error),
        step: "ensure",
        type: "failed",
      });
      return false;
    } finally {
      buildsInFlight.delete(key);
    }
  })();
  buildsInFlight.set(key, run);
  return run;
};

/**
 * Starts [`ensureCodedbIndex`] without waiting for it: opening a project must
 * not delay the first turn, but the index is warm by the time a Mission needs it.
 */
export const warmCodedbIndex = (
  cwd: string,
  options: CodedbIndexOptions = {},
): void => {
  void ensureCodedbIndex(cwd, options);
};

/** The CoW copy commands this platform supports, best first. */
const cowCopyCommands = (
  source: string,
  target: string,
): readonly (readonly string[])[] => {
  if (process.platform === "linux") {
    return [["cp", "--reflink=auto", "-r", source, target]];
  }
  if (process.platform === "darwin") {
    return [
      ["cp", "-cR", source, target],
      ["cp", "-R", source, target],
    ];
  }
  return [];
};

const runFirstCommand = async (
  commands: readonly (readonly string[])[],
  index: number,
  timeoutMs: number,
): Promise<boolean> => {
  const args = commands[index];
  if (args === undefined) {
    return false;
  }
  const [command, ...rest] = args;
  if (command !== undefined && (await runProcess(command, rest, timeoutMs))) {
    return true;
  }
  return runFirstCommand(commands, index + 1, timeoutMs);
};

/**
 * Copies `source` onto the not-yet-existing `target`, preferring a CoW clone:
 * `cp --reflink=auto -r` on Linux, `cp -cR` on macOS (rolled back to `cp -R`
 * when the filesystem has no `clonefile`), and a recursive `fs.cpSync` last.
 */
const copyIndexDirectory = async (
  source: string,
  target: string,
  options: CodedbIndexOptions,
): Promise<boolean> => {
  const timeoutMs = options.cloneTimeoutMs ?? CODEDB_CLONE_TIMEOUT_MS;
  if (await runFirstCommand(cowCopyCommands(source, target), 0, timeoutMs)) {
    return true;
  }
  fs.rmSync(target, { force: true, recursive: true });
  try {
    fs.cpSync(source, target, { recursive: true });
    return true;
  } catch {
    return false;
  }
};

/**
 * CoW-clones `fromCwd`'s `~/.codedb` project directory onto `toCwd`'s, so a
 * Mission or Worker worktree starts with the parent's warm index. The clone is
 * left owning itself: `project.txt` names the new checkout and the parent's
 * `cli-daemon.lock` is dropped. Resolves `false` when there is nothing to
 * clone, the target already has an index, or the copy failed — never throws.
 */
export const cloneCodedbIndex = async (
  fromCwd: string,
  toCwd: string,
  options: CodedbIndexOptions = {},
): Promise<boolean> => {
  if (!codedbIndexSeedingEnabled(options)) {
    return false;
  }
  try {
    const source = codedbIndexDir(fromCwd, options.homeDir);
    const target = codedbIndexDir(toCwd, options.homeDir);
    if (source === target || !codedbIndexPresent(fromCwd, options)) {
      return false;
    }
    if (pathExists(target)) {
      return false;
    }
    fs.mkdirSync(path.dirname(target), { recursive: true });
    const copy = options.copyDirectory ?? copyIndexDirectory;
    if (!(await copy(source, target, options))) {
      fs.rmSync(target, { force: true, recursive: true });
      return false;
    }
    fs.rmSync(path.join(target, CODEDB_LOCK_FILE), { force: true });
    fs.writeFileSync(
      path.join(target, CODEDB_PROJECT_FILE),
      canonicalCodedbCwd(toCwd),
    );
    emit(options, { from: source, to: target, type: "cloned" });
    return true;
  } catch (error) {
    emit(options, { message: messageOf(error), step: "clone", type: "failed" });
    return false;
  }
};

/**
 * Seeds one checkout from another: make sure the parent index exists (waiting
 * for it, so a Mission does not start cold) and then CoW-clone it down. This is
 * the `Main → Mission` and `Mission → Work Slice` step; never throws.
 */
export const seedCodedbIndex = async (
  fromCwd: string,
  toCwd: string,
  options: CodedbIndexOptions = {},
): Promise<boolean> => {
  if (!codedbIndexSeedingEnabled(options)) {
    return false;
  }
  if (canonicalCodedbCwd(fromCwd) === canonicalCodedbCwd(toCwd)) {
    return false;
  }
  const ready = await ensureCodedbIndex(fromCwd, options);
  if (!ready) {
    return false;
  }
  return cloneCodedbIndex(fromCwd, toCwd, options);
};

/**
 * Drops `cwd`'s cached index — an archived Mission or a released Worker
 * worktree leaves nothing behind. Synchronous and unguarded: a missing
 * directory is not an error.
 */
export const pruneCodedbIndex = (
  cwd: string,
  options: CodedbIndexOptions = {},
): void => {
  try {
    fs.rmSync(codedbIndexDir(cwd, options.homeDir), {
      force: true,
      recursive: true,
    });
    emit(options, { cwd, type: "pruned" });
  } catch (error) {
    emit(options, { message: messageOf(error), step: "prune", type: "failed" });
  }
};
