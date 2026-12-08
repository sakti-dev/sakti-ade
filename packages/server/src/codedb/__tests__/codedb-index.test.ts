import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { setTimeout } from "node:timers/promises";

import { afterEach, describe, expect, it } from "vite-plus/test";

import type { CodedbIndexOptions } from "../codedb-index.ts";
import {
  canonicalCodedbCwd,
  codedbIndexDir,
  codedbIndexPresent,
  codedbIndexSeedingEnabled,
  codedbProjectHash,
  cloneCodedbIndex,
  ensureCodedbIndex,
  pruneCodedbIndex,
  seedCodedbIndex,
  warmCodedbIndex,
  wyhash64,
} from "../codedb-index.ts";
import { resolveCodedbBinary } from "../codedb-bundle.ts";

const tempDirs: string[] = [];

const makeTempDir = (): string => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-codedb-index-"));
  tempDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir !== undefined) {
      fs.rmSync(dir, { force: true, recursive: true });
    }
  }
});

const utf8 = (text: string): Uint8Array => new Uint8Array(Buffer.from(text));

const hexOf = (hash: bigint): string => hash.toString(16).padStart(16, "0");

/**
 * `lib/std/hash/wyhash.zig`'s own vectors, which are the upstream wyhash
 * `test_vector.cpp` values: the contract `codedb` and `codegraff` inherit.
 */
const WYHASH_VECTORS: readonly {
  readonly expected: string;
  readonly input: string;
  readonly seed: bigint;
}[] = [
  { expected: "0409638ee2bde459", input: "", seed: 0n },
  { expected: "a8412d091b5fe0a9", input: "a", seed: 1n },
  { expected: "32dd92e4b2915153", input: "abc", seed: 2n },
  { expected: "8619124089a3a16b", input: "message digest", seed: 3n },
  { expected: "7a43afb61d7f5f40", input: "abcdefghijklmnopqrstuvwxyz", seed: 4n },
  {
    expected: "ff42329b90e50d58",
    input: "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
    seed: 5n,
  },
  {
    expected: "c39cab13b115aad3",
    input: "12345678901234567890123456789012345678901234567890123456789012345678901234567890",
    seed: 6n,
  },
];

/** Seeds a fake `~/.codedb/projects/<hash>/` with the files `codedb` writes. */
const writeIndexDir = (
  homeDir: string,
  cwd: string,
  extras: { readonly lock?: boolean } = {},
): string => {
  const dir = codedbIndexDir(cwd, homeDir);
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, "codedb.snapshot"), "snapshot:v1");
  fs.writeFileSync(path.join(dir, "trigram.dat"), "trigram:v1");
  fs.writeFileSync(path.join(dir, "project.txt"), canonicalCodedbCwd(cwd));
  if (extras.lock !== false) {
    fs.writeFileSync(path.join(dir, "cli-daemon.lock"), "1234");
  }
  return dir;
};

/** Polls for an index that a background build is expected to create. */
const waitForIndex = async (
  cwd: string,
  homeDir: string,
  attemptsLeft: number,
): Promise<boolean> => {
  if (codedbIndexPresent(cwd, { homeDir })) {
    return true;
  }
  if (attemptsLeft <= 0) {
    return false;
  }
  await setTimeout(10);
  return waitForIndex(cwd, homeDir, attemptsLeft - 1);
};

/** An injected `codedb` that records its invocations and indexes on `tree`. */
const recordingRunner = (input: {
  readonly calls: string[];
  readonly onTree?: (() => void) | undefined;
}): NonNullable<CodedbIndexOptions["runCodedb"]> => {
  const run = (args: readonly string[]): Promise<boolean> => {
    input.calls.push(args.join(" "));
    const command = args.at(-1);
    if (command === "tree") {
      input.onTree?.();
    }
    return Promise.resolve(true);
  };
  return run;
};

describe("wyhash64", () => {
  it("matches the Zig std.hash.Wyhash vectors", () => {
    for (const vector of WYHASH_VECTORS) {
      expect(hexOf(wyhash64(vector.seed, utf8(vector.input)))).toBe(
        vector.expected,
      );
    }
  });

  it("hashes the empty input and single bytes without throwing", () => {
    expect(hexOf(wyhash64(0n, new Uint8Array()))).toBe("0409638ee2bde459");
    expect(hexOf(wyhash64(0n, utf8("z")))).not.toBe("0409638ee2bde459");
  });
});

describe("codedbProjectHash / codedbIndexDir", () => {
  it("formats the directory key as 16 lowercase hex characters", () => {
    expect(codedbProjectHash("/tmp/example-repo")).toMatch(/^[\da-f]{16}$/u);
  });

  it("reproduces the key the codedb binary creates for a checkout", () => {
    // Captured from `codedb /tmp/wytest/repo status`, which created
    // `~/.codedb/projects/bfb941fa2b4dcf5` (Zig prints the key unpadded).
    expect(codedbProjectHash("/tmp/wytest/repo")).toBe("0bfb941fa2b4dcf5");
  });

  it("canonicalizes the cwd, so a symlinked checkout shares one index", () => {
    const root = makeTempDir();
    const real = path.join(root, "repo");
    const link = path.join(root, "link");
    fs.mkdirSync(real);
    fs.symlinkSync(real, link, "dir");
    expect(codedbProjectHash(link)).toBe(codedbProjectHash(real));
  });

  it("falls back to path.resolve for a cwd that does not exist yet", () => {
    const missing = "/tmp/sakti-codedb-index-missing-dir";
    expect(codedbProjectHash(missing)).toBe(
      codedbProjectHash(path.resolve(missing)),
    );
  });

  it("builds ~/.codedb/projects/<hash> under the injected home", () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    expect(codedbIndexDir(cwd, homeDir)).toBe(
      path.join(homeDir, ".codedb", "projects", codedbProjectHash(cwd)),
    );
  });

  it("names the same project directory codedb itself would", () => {
    const binary = resolveCodedbBinary();
    if (binary === null) {
      // No binary on this machine: the pinned vector above stays the contract.
      expect(codedbProjectHash("/tmp/wytest/repo")).toBe("0bfb941fa2b4dcf5");
      return;
    }
    const root = makeTempDir();
    const homeDir = path.join(root, "home");
    const repo = path.join(root, "repo");
    fs.mkdirSync(homeDir, { recursive: true });
    fs.mkdirSync(path.join(repo, "src"), { recursive: true });
    fs.writeFileSync(path.join(repo, "src", "main.ts"), "export const a = 1;\n");
    const probed = spawnSync(binary.path, [repo, "status"], {
      encoding: "utf-8",
      env: { ...process.env, HOME: homeDir },
      timeout: 20_000,
    });
    expect(probed.error ?? null).toBeNull();
    const projectsDir = path.join(homeDir, ".codedb", "projects");
    const created = fs.existsSync(projectsDir) ? fs.readdirSync(projectsDir) : [];
    expect(created).toHaveLength(1);
    const [directory] = created;
    expect(directory).toBeDefined();
    // Zig formats with `{x}` (unpadded) here, so compare the numeric value.
    expect(BigInt(`0x${directory ?? "0"}`)).toBe(
      BigInt(`0x${codedbProjectHash(repo)}`),
    );
  });
});

describe("cloneCodedbIndex", () => {
  it("clones Main -> Mission, rewriting project.txt and dropping the lock", async () => {
    const homeDir = makeTempDir();
    const mainCwd = makeTempDir();
    const missionCwd = makeTempDir();
    const source = writeIndexDir(homeDir, mainCwd);

    const cloned = await cloneCodedbIndex(mainCwd, missionCwd, {
      enabled: true,
      homeDir,
    });

    expect(cloned).toBe(true);
    const target = codedbIndexDir(missionCwd, homeDir);
    expect(target).not.toBe(source);
    expect(fs.readFileSync(path.join(target, "codedb.snapshot"), "utf-8")).toBe(
      "snapshot:v1",
    );
    expect(fs.readFileSync(path.join(target, "trigram.dat"), "utf-8")).toBe(
      "trigram:v1",
    );
    expect(fs.readFileSync(path.join(target, "project.txt"), "utf-8")).toBe(
      canonicalCodedbCwd(missionCwd),
    );
    expect(fs.existsSync(path.join(target, "cli-daemon.lock"))).toBe(false);
    // The parent index is untouched: it keeps serving the Main checkout.
    expect(fs.readFileSync(path.join(source, "project.txt"), "utf-8")).toBe(
      canonicalCodedbCwd(mainCwd),
    );
    expect(fs.existsSync(path.join(source, "cli-daemon.lock"))).toBe(true);
  });

  it("chains Mission -> Work Slice so every Worker inherits the frozen contracts", async () => {
    const homeDir = makeTempDir();
    const mainCwd = makeTempDir();
    const missionCwd = makeTempDir();
    const workerCwd = makeTempDir();
    writeIndexDir(homeDir, mainCwd);

    expect(
      await cloneCodedbIndex(mainCwd, missionCwd, { enabled: true, homeDir }),
    ).toBe(true);
    expect(
      await cloneCodedbIndex(missionCwd, workerCwd, { enabled: true, homeDir }),
    ).toBe(true);

    const workerDir = codedbIndexDir(workerCwd, homeDir);
    expect(fs.readFileSync(path.join(workerDir, "codedb.snapshot"), "utf-8")).toBe(
      "snapshot:v1",
    );
    expect(fs.readFileSync(path.join(workerDir, "project.txt"), "utf-8")).toBe(
      canonicalCodedbCwd(workerCwd),
    );
    expect(fs.existsSync(path.join(workerDir, "cli-daemon.lock"))).toBe(false);
  });

  it("does nothing when the source has no index", async () => {
    const homeDir = makeTempDir();
    const mainCwd = makeTempDir();
    const missionCwd = makeTempDir();
    fs.mkdirSync(codedbIndexDir(mainCwd, homeDir), { recursive: true });

    expect(
      await cloneCodedbIndex(mainCwd, missionCwd, { enabled: true, homeDir }),
    ).toBe(false);
    expect(fs.existsSync(codedbIndexDir(missionCwd, homeDir))).toBe(false);
  });

  it("keeps an existing target index instead of overwriting it", async () => {
    const homeDir = makeTempDir();
    const mainCwd = makeTempDir();
    const missionCwd = makeTempDir();
    writeIndexDir(homeDir, mainCwd);
    const target = writeIndexDir(homeDir, missionCwd);
    fs.writeFileSync(path.join(target, "codedb.snapshot"), "snapshot:v2");

    expect(
      await cloneCodedbIndex(mainCwd, missionCwd, { enabled: true, homeDir }),
    ).toBe(false);
    expect(
      fs.readFileSync(path.join(target, "codedb.snapshot"), "utf-8"),
    ).toBe(
      "snapshot:v2",
    );
  });

  it("refuses to clone a checkout onto itself", async () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    writeIndexDir(homeDir, cwd);
    expect(await cloneCodedbIndex(cwd, cwd, { homeDir })).toBe(false);
  });

  it("rolls the partial copy back when the copy fails", async () => {
    const homeDir = makeTempDir();
    const mainCwd = makeTempDir();
    const missionCwd = makeTempDir();
    writeIndexDir(homeDir, mainCwd);
    const target = codedbIndexDir(missionCwd, homeDir);

    const cloned = await cloneCodedbIndex(mainCwd, missionCwd, {
      copyDirectory: (source, destination) => {
        fs.mkdirSync(destination, { recursive: true });
        fs.copyFileSync(
          path.join(source, "codedb.snapshot"),
          path.join(destination, "codedb.snapshot"),
        );
        return Promise.resolve(false);
      },
      homeDir,
    });

    expect(cloned).toBe(false);
    expect(fs.existsSync(target)).toBe(false);
  });

  it("stays inert while SAKTI_CODEDB_AUTO_INSTALL=0", async () => {
    const homeDir = makeTempDir();
    const mainCwd = makeTempDir();
    const missionCwd = makeTempDir();
    writeIndexDir(homeDir, mainCwd);

    const cloned = await cloneCodedbIndex(mainCwd, missionCwd, {
      environment: { SAKTI_CODEDB_AUTO_INSTALL: "0" },
      homeDir,
    });

    expect(cloned).toBe(false);
    expect(fs.existsSync(codedbIndexDir(missionCwd, homeDir))).toBe(false);
  });
});

describe("ensureCodedbIndex", () => {
  it("resolves true without spawning when the index is already there", async () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    writeIndexDir(homeDir, cwd);
    let spawned = 0;

    const ready = await ensureCodedbIndex(cwd, {
      homeDir,
      runCodedb: () => {
        spawned += 1;
        return Promise.resolve(true);
      },
    });

    expect(ready).toBe(true);
    expect(spawned).toBe(0);
  });

  it("treats a cwd-local codedb.snapshot as an existing index", async () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    fs.writeFileSync(path.join(cwd, "codedb.snapshot"), "local");
    expect(codedbIndexPresent(cwd, { homeDir })).toBe(true);
    let spawned = 0;

    const ready = await ensureCodedbIndex(cwd, {
      homeDir,
      runCodedb: () => {
        spawned += 1;
        return Promise.resolve(true);
      },
    });

    expect(ready).toBe(true);
    expect(spawned).toBe(0);
  });

  it("probes with status and indexes with tree", async () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    const calls: string[] = [];
    const runCodedb = recordingRunner({
      calls,
      onTree: () => {
        writeIndexDir(homeDir, cwd, { lock: false });
      },
    });

    const ready = await ensureCodedbIndex(cwd, {
      enabled: true,
      homeDir,
      runCodedb,
    });

    expect(ready).toBe(true);
    expect(calls).toEqual([
      `${canonicalCodedbCwd(cwd)} status`,
      `${canonicalCodedbCwd(cwd)} tree`,
    ]);
  });

  it("shares one build between concurrent callers (single-flight)", async () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    const calls: string[] = [];
    const runCodedb = recordingRunner({
      calls,
      onTree: () => {
        writeIndexDir(homeDir, cwd, { lock: false });
      },
    });

    const results = await Promise.all([
      ensureCodedbIndex(cwd, { enabled: true, homeDir, runCodedb }),
      ensureCodedbIndex(cwd, { enabled: true, homeDir, runCodedb }),
      ensureCodedbIndex(cwd, { enabled: true, homeDir, runCodedb }),
    ]);

    expect(results).toEqual([true, true, true]);
    expect(calls).toEqual([
      `${canonicalCodedbCwd(cwd)} status`,
      `${canonicalCodedbCwd(cwd)} tree`,
    ]);
  });

  it("gives up on a hanging codedb within the timeout cap", async () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    const stub = path.join(makeTempDir(), "codedb");
    fs.writeFileSync(stub, "#!/bin/sh\nexec sleep 30\n", { mode: 0o755 });
    const startedAt = Date.now();

    const ready = await ensureCodedbIndex(cwd, {
      binaryPath: stub,
      homeDir,
      timeoutMs: 250,
    });

    expect(ready).toBe(false);
    expect(Date.now() - startedAt).toBeLessThan(10_000);
  });

  it("fails open when this machine has no codedb", async () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    expect(await ensureCodedbIndex(cwd, { binaryPath: null, homeDir })).toBe(
      false,
    );
  });

  it("fails open on a binary that cannot be executed", async () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    const missing = path.join(makeTempDir(), "not-a-binary");
    expect(
      await ensureCodedbIndex(cwd, { binaryPath: missing, homeDir }),
    ).toBe(false);
  });

  it("hands the injected home to the codedb subprocess", async () => {
    const homeDir = fs.realpathSync(makeTempDir());
    const cwd = makeTempDir();
    const log = path.join(makeTempDir(), "home.log");
    const stub = path.join(makeTempDir(), "codedb");
    // `codedb` keeps its index under `$HOME/.codedb`, so the traversal it sees
    // must be the one this module reads.
    fs.writeFileSync(stub, '#!/bin/sh\nprintf "%s" "$HOME" > "$SAKTI_HOME_LOG"\n', {
      mode: 0o755,
    });

    await ensureCodedbIndex(cwd, {
      binaryPath: stub,
      enabled: true,
      environment: { SAKTI_HOME_LOG: log },
      homeDir,
      timeoutMs: 10_000,
    });

    expect(fs.readFileSync(log, "utf-8")).toBe(homeDir);
  });

  it("stays inert while seeding is disabled", async () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    let spawned = 0;
    const runCodedb = (): Promise<boolean> => {
      spawned += 1;
      return Promise.resolve(true);
    };

    const disabled = await ensureCodedbIndex(cwd, {
      homeDir,
      runCodedb,
      enabled: false,
    });
    const optedOut = await ensureCodedbIndex(cwd, {
      environment: { SAKTI_CODEDB_AUTO_INSTALL: "0" },
      homeDir,
      runCodedb,
    });

    expect(disabled).toBe(false);
    expect(optedOut).toBe(false);
    expect(spawned).toBe(0);
    expect(
      codedbIndexSeedingEnabled({
        environment: { SAKTI_CODEDB_AUTO_INSTALL: "0" },
      }),
    ).toBe(false);
    expect(codedbIndexSeedingEnabled({ enabled: true })).toBe(true);
  });
});

describe("warmCodedbIndex", () => {
  it("returns before the build finishes and still lands the index", async () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    const calls: string[] = [];
    const runCodedb = recordingRunner({
      calls,
      onTree: () => {
        writeIndexDir(homeDir, cwd, { lock: false });
      },
    });

    warmCodedbIndex(cwd, { enabled: true, homeDir, runCodedb });

    // Returning before the index exists is the whole point: opening a project
    // must not wait on a full scan.
    expect(codedbIndexPresent(cwd, { homeDir })).toBe(false);
    expect(await waitForIndex(cwd, homeDir, 100)).toBe(true);
    expect(calls).toEqual([
      `${canonicalCodedbCwd(cwd)} status`,
      `${canonicalCodedbCwd(cwd)} tree`,
    ]);
  });
});

describe("seedCodedbIndex", () => {
  it("builds the parent index and clones it down in one step", async () => {
    const homeDir = makeTempDir();
    const mainCwd = makeTempDir();
    const missionCwd = makeTempDir();
    const calls: string[] = [];
    const runCodedb = recordingRunner({
      calls,
      onTree: () => {
        writeIndexDir(homeDir, mainCwd, { lock: false });
      },
    });

    const seeded = await seedCodedbIndex(mainCwd, missionCwd, {
      enabled: true,
      homeDir,
      runCodedb,
    });

    expect(seeded).toBe(true);
    expect(fs.existsSync(path.join(codedbIndexDir(missionCwd, homeDir), "codedb.snapshot"))).toBe(
      true,
    );
    expect(fs.readFileSync(path.join(codedbIndexDir(missionCwd, homeDir), "project.txt"), "utf-8")).toBe(
      canonicalCodedbCwd(missionCwd),
    );
  });

  it("clones an existing parent index without rebuilding it", async () => {
    const homeDir = makeTempDir();
    const mainCwd = makeTempDir();
    const workerCwd = makeTempDir();
    writeIndexDir(homeDir, mainCwd);
    let spawned = 0;

    const seeded = await seedCodedbIndex(mainCwd, workerCwd, {
      enabled: true,
      homeDir,
      runCodedb: () => {
        spawned += 1;
        return Promise.resolve(true);
      },
    });

    expect(seeded).toBe(true);
    expect(spawned).toBe(0);
  });

  it("is a no-op when the parent cannot be indexed", async () => {
    const homeDir = makeTempDir();
    const mainCwd = makeTempDir();
    const missionCwd = makeTempDir();

    expect(
      await seedCodedbIndex(mainCwd, missionCwd, {
        binaryPath: null,
        homeDir,
      }),
    ).toBe(false);
    expect(fs.existsSync(codedbIndexDir(missionCwd, homeDir))).toBe(false);
  });

  it("is a no-op when parent and child are the same checkout", async () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    writeIndexDir(homeDir, cwd);
    expect(await seedCodedbIndex(cwd, cwd, { homeDir })).toBe(false);
  });
});

describe("pruneCodedbIndex", () => {
  it("removes the cached project directory", () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    const dir = writeIndexDir(homeDir, cwd);
    expect(fs.existsSync(dir)).toBe(true);

    pruneCodedbIndex(cwd, { homeDir });

    expect(fs.existsSync(dir)).toBe(false);
    expect(codedbIndexPresent(cwd, { homeDir })).toBe(false);
  });

  it("is idempotent for a checkout that was never indexed", () => {
    const homeDir = makeTempDir();
    const cwd = makeTempDir();
    expect(() => {
      pruneCodedbIndex(cwd, { homeDir });
      pruneCodedbIndex(cwd, { homeDir });
    }).not.toThrow();
  });
});
