import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { afterEach, describe, expect, it } from "vite-plus/test";

import type { CodedbEvent, CodedbOptions } from "../codedb-bundle.ts";
import {
  compareCodedbVersions,
  composedCodedbPath,
  ensureManagedCodedb,
  keepCodedbCurrent,
  maybeCheckCodedbSoon,
  parseCodedbVersion,
  readCodedbVersion,
  resolveCodedbBinary,
  seedManagedCodedb,
} from "../codedb-bundle.ts";

const PLATFORM = "linux" as const;
const ARCH = "x64";
/** Release asset for `linux` + `x64`, as pinned in the manifest. */
const ASSET = "codedb-linux-x86_64";
const RELEASE_TAG = "v0.2.5866";

const tempDirs: string[] = [];

const makeTempDir = (): string => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-codedb-"));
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

/** A `codedb` stand-in that answers `--version` like the real binary. */
const writeStubBinary = (file: string, version: string): void => {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, `#!/bin/sh\necho 'codedb ${version}'\n`, {
    mode: 0o755,
  });
};

const sha256 = (bytes: Uint8Array): string =>
  createHash("sha256").update(bytes).digest("hex");

const stubBinaryBytes = (version: string): Uint8Array =>
  new TextEncoder().encode(`#!/bin/sh\necho 'codedb ${version}'\n`);

/** `~/.sakti/tools/bin` stand-in for one test, never the real home directory. */
const managedDirIn = (dir: string): string => path.join(dir, "tools", "bin");

const stagedLeftovers = (dir: string): readonly string[] => {
  if (!fs.existsSync(dir)) {
    return [];
  }
  return fs.readdirSync(dir).filter((name) => name.startsWith(".codedb."));
};

interface ReleaseStubOptions {
  readonly payload: Uint8Array;
  /** Listed digest; defaults to the payload's real SHA-256. */
  readonly digest?: string | undefined;
}

interface ReleaseStub {
  readonly fetchBytes: (url: string) => Promise<Uint8Array>;
  readonly downloads: () => readonly string[];
}

/** Serves `checksums.sha256` + the single asset a release install needs. */
const releaseStub = (options: ReleaseStubOptions): ReleaseStub => {
  const downloads: string[] = [];
  const digest = options.digest ?? sha256(options.payload);
  return {
    downloads: () => [...downloads],
    fetchBytes: (url: string): Promise<Uint8Array> => {
      downloads.push(url);
      if (url.endsWith("checksums.sha256")) {
        return Promise.resolve(
          new TextEncoder().encode(`${digest}  ${ASSET}\n`)
        );
      }
      if (url.endsWith(ASSET)) {
        return Promise.resolve(options.payload);
      }
      return Promise.reject(new Error(`unexpected codedb download: ${url}`));
    },
  };
};

const installOptions = (dir: string, release: ReleaseStub): CodedbOptions => ({
  arch: ARCH,
  autoInstall: true,
  fetchBytes: release.fetchBytes,
  fetchReleaseTag: () => Promise.resolve(RELEASE_TAG),
  managedDir: managedDirIn(dir),
  platform: PLATFORM,
});

describe("codedb version comparison", () => {
  it("parses release tags and --version output", () => {
    expect(parseCodedbVersion("v0.2.5866")).toStrictEqual([0, 2, 5866]);
    expect(parseCodedbVersion("codedb 0.2.5866\n")).toStrictEqual([0, 2, 5866]);
    expect(parseCodedbVersion("codedb dev")).toBeNull();
  });

  it("compares dotted numerics numerically, not as strings", () => {
    expect(compareCodedbVersions([0, 2, 10], [0, 2, 9])).toBe(1);
    expect(compareCodedbVersions([0, 10, 0], [0, 9, 9])).toBe(1);
    expect(compareCodedbVersions([0, 2, 9], [0, 2, 5866])).toBe(-1);
  });

  it("treats a missing component as zero", () => {
    expect(compareCodedbVersions([1, 2], [1, 2, 0])).toBe(0);
    expect(compareCodedbVersions([1], [1, 0, 1])).toBe(-1);
  });
});

describe("codedb release install", () => {
  it.skipIf(process.platform === "win32")(
    "installs a checksum-verified release atomically, then reads as current",
    async () => {
      const dir = makeTempDir();
      const release = releaseStub({ payload: stubBinaryBytes("0.2.5866") });
      const options = installOptions(dir, release);

      const installed = await ensureManagedCodedb(options);
      expect(installed?.status).toBe("installed");
      expect(stagedLeftovers(managedDirIn(dir))).toStrictEqual([]);
      expect(
        readCodedbVersion(path.join(managedDirIn(dir), "codedb"))
      ).toStrictEqual([0, 2, 5866]);

      const again = await ensureManagedCodedb(options);
      expect(again).toStrictEqual({ status: "current", version: [0, 2, 5866] });
      // One checksum list + one asset on the first install, nothing after.
      expect(release.downloads()).toHaveLength(2);
    }
  );

  it("rejects a download whose SHA-256 does not match the release", async () => {
    const dir = makeTempDir();
    const release = releaseStub({
      digest: "0".repeat(64),
      payload: stubBinaryBytes("0.2.5866"),
    });

    await expect(
      ensureManagedCodedb(installOptions(dir, release))
    ).rejects.toThrow(/failed its checksum/u);
    expect(fs.existsSync(path.join(managedDirIn(dir), "codedb"))).toBe(false);
    expect(stagedLeftovers(managedDirIn(dir))).toStrictEqual([]);
  });

  it("refuses a binary that does not run and cleans up the staging file", async () => {
    const dir = makeTempDir();
    const release = releaseStub({
      payload: new TextEncoder().encode("not a program\n"),
    });

    await expect(
      ensureManagedCodedb(installOptions(dir, release))
    ).rejects.toThrow(/does not run on this computer/u);
    expect(fs.existsSync(path.join(managedDirIn(dir), "codedb"))).toBe(false);
    expect(stagedLeftovers(managedDirIn(dir))).toStrictEqual([]);
  });

  it.skipIf(process.platform === "win32")(
    "never downgrades a managed copy that is already newer",
    async () => {
      const dir = makeTempDir();
      writeStubBinary(path.join(managedDirIn(dir), "codedb"), "0.2.5867");
      const release = releaseStub({ payload: stubBinaryBytes("0.2.5866") });

      const outcome = await ensureManagedCodedb(installOptions(dir, release));

      expect(outcome).toStrictEqual({
        status: "current",
        version: [0, 2, 5867],
      });
      expect(release.downloads()).toStrictEqual([]);
    }
  );

  it("shares one install between concurrent checks", async () => {
    const dir = makeTempDir();
    const release = releaseStub({ payload: stubBinaryBytes("0.2.5866") });
    const options = installOptions(dir, release);

    const outcomes = await Promise.all([
      ensureManagedCodedb(options),
      ensureManagedCodedb(options),
    ]);

    expect(outcomes[0]).toStrictEqual(outcomes[1]);
    expect(release.downloads()).toHaveLength(2);
  });
});

describe("codedb PATH composition", () => {
  it.skipIf(process.platform === "win32")(
    "appends the managed directory last so a user-installed codedb wins",
    () => {
      const dir = makeTempDir();
      const userBin = path.join(dir, "user-bin");
      const managedDir = managedDirIn(dir);
      writeStubBinary(path.join(userBin, "codedb"), "9.9.9");
      writeStubBinary(path.join(managedDir, "codedb"), "0.2.5866");

      const composed = composedCodedbPath(userBin, {
        managedDir,
        platform: PLATFORM,
      });
      expect(composed.split(path.delimiter)).toStrictEqual([
        userBin,
        managedDir,
      ]);

      const resolution = resolveCodedbBinary({
        bundledPath: null,
        environment: { PATH: composed },
        managedDir,
        platform: PLATFORM,
      });
      expect(resolution).toStrictEqual({
        path: path.join(userBin, "codedb"),
        source: "path",
      });
    }
  );

  it.skipIf(process.platform === "win32")(
    "falls back from PATH to managed to the read-only bundle",
    () => {
      const dir = makeTempDir();
      const managedDir = managedDirIn(dir);
      const bundled = path.join(dir, "bundle", "codedb");
      const emptyPath = path.join(dir, "empty-bin");
      fs.mkdirSync(emptyPath, { recursive: true });

      expect(
        resolveCodedbBinary({
          bundledPath: bundled,
          environment: { PATH: emptyPath },
          managedDir,
          platform: PLATFORM,
        })
      ).toBeNull();

      writeStubBinary(bundled, "0.2.5866");
      expect(
        resolveCodedbBinary({
          bundledPath: bundled,
          environment: { PATH: emptyPath },
          managedDir,
          platform: PLATFORM,
        })
      ).toStrictEqual({ path: bundled, source: "bundled" });

      writeStubBinary(path.join(managedDir, "codedb"), "0.2.5865");
      expect(
        resolveCodedbBinary({
          bundledPath: bundled,
          environment: { PATH: emptyPath },
          managedDir,
          platform: PLATFORM,
        })
      ).toStrictEqual({
        path: path.join(managedDir, "codedb"),
        source: "managed",
      });
    }
  );

  it("does not duplicate the managed directory and keeps order otherwise", () => {
    const dir = makeTempDir();
    const managedDir = managedDirIn(dir);
    const composed = composedCodedbPath(
      `/usr/bin:/bin${path.delimiter}${managedDir}`,
      {
        managedDir,
        platform: PLATFORM,
      }
    );
    expect(composed.split(path.delimiter)).toStrictEqual([
      "/usr/bin",
      "/bin",
      managedDir,
    ]);
    expect(
      composedCodedbPath(undefined, { managedDir, platform: PLATFORM })
    ).toBe(managedDir);
  });
});

describe("codedb seeding from the bundle", () => {
  it.skipIf(process.platform === "win32")(
    "installs the bundled binary when the managed copy is missing",
    () => {
      const dir = makeTempDir();
      const bundled = path.join(dir, "bundle", "codedb");
      writeStubBinary(bundled, "0.2.5866");

      const seeded = seedManagedCodedb({
        autoInstall: true,
        bundledPath: bundled,
        managedDir: managedDirIn(dir),
        platform: PLATFORM,
      });

      expect(seeded).toStrictEqual({ from: null, to: [0, 2, 5866] });
      expect(
        readCodedbVersion(path.join(managedDirIn(dir), "codedb"))
      ).toStrictEqual([0, 2, 5866]);
    }
  );

  it.skipIf(process.platform === "win32")(
    "replaces an older managed copy but skips a newer or equal one",
    () => {
      const dir = makeTempDir();
      const bundled = path.join(dir, "bundle", "codedb");
      const managed = path.join(managedDirIn(dir), "codedb");
      writeStubBinary(bundled, "0.2.5866");
      writeStubBinary(managed, "0.2.5000");

      const upgraded = seedManagedCodedb({
        autoInstall: true,
        bundledPath: bundled,
        managedDir: managedDirIn(dir),
        platform: PLATFORM,
      });
      expect(upgraded).toStrictEqual({ from: [0, 2, 5000], to: [0, 2, 5866] });

      expect(
        seedManagedCodedb({
          autoInstall: true,
          bundledPath: bundled,
          managedDir: managedDirIn(dir),
          platform: PLATFORM,
        })
      ).toBeNull();

      writeStubBinary(managed, "0.2.5867");
      expect(
        seedManagedCodedb({
          autoInstall: true,
          bundledPath: bundled,
          managedDir: managedDirIn(dir),
          platform: PLATFORM,
        })
      ).toBeNull();
      expect(readCodedbVersion(managed)).toStrictEqual([0, 2, 5867]);
    }
  );

  it("does nothing without a bundle to seed from", () => {
    const dir = makeTempDir();
    expect(
      seedManagedCodedb({
        autoInstall: true,
        bundledPath: null,
        managedDir: managedDirIn(dir),
        platform: PLATFORM,
      })
    ).toBeNull();
    expect(fs.existsSync(path.join(managedDirIn(dir), "codedb"))).toBe(false);
  });
});

describe("SAKTI_CODEDB_AUTO_INSTALL=0", () => {
  const disabledEnvironment = { SAKTI_CODEDB_AUTO_INSTALL: "0" };

  it.skipIf(process.platform === "win32")(
    "skips seeding and never reaches the network",
    async () => {
      const dir = makeTempDir();
      const bundled = path.join(dir, "bundle", "codedb");
      writeStubBinary(bundled, "0.2.5866");
      const network: string[] = [];
      const options: CodedbOptions = {
        arch: ARCH,
        bundledPath: bundled,
        environment: disabledEnvironment,
        fetchBytes: (url: string) => {
          network.push(url);
          return Promise.resolve(new Uint8Array());
        },
        fetchReleaseTag: () => {
          network.push("latest");
          return Promise.resolve(RELEASE_TAG);
        },
        managedDir: managedDirIn(dir),
        platform: PLATFORM,
      };

      expect(seedManagedCodedb(options)).toBeNull();
      await expect(ensureManagedCodedb(options)).resolves.toBeNull();
      await expect(maybeCheckCodedbSoon(options)).resolves.toBeUndefined();
      expect(network).toStrictEqual([]);
      expect(fs.existsSync(path.join(managedDirIn(dir), "codedb"))).toBe(false);
    }
  );

  it("leaves the hourly updater idle", () => {
    const dir = makeTempDir();
    const bundled = path.join(dir, "bundle", "codedb");
    writeStubBinary(bundled, "0.2.5866");
    const events: CodedbEvent[] = [];
    const updater = keepCodedbCurrent({
      bundledPath: bundled,
      environment: disabledEnvironment,
      initialDelayMs: 60_000,
      managedDir: managedDirIn(dir),
      onEvent: (event) => events.push(event),
      platform: PLATFORM,
    });

    updater.stop();

    expect(events).toStrictEqual([]);
    expect(fs.existsSync(path.join(managedDirIn(dir), "codedb"))).toBe(false);
  });
});

describe("codedb check pacing", () => {
  it("checks at most once per debounce window", async () => {
    const dir = makeTempDir();
    let clock = 0;
    let tagLookups = 0;
    const release = releaseStub({ payload: stubBinaryBytes("0.2.5866") });
    const options: CodedbOptions = {
      ...installOptions(dir, release),
      fetchReleaseTag: () => {
        tagLookups += 1;
        return Promise.resolve(RELEASE_TAG);
      },
      now: () => clock,
    };

    await maybeCheckCodedbSoon(options);
    expect(tagLookups).toBe(1);

    clock += 9 * 60 * 1000;
    await maybeCheckCodedbSoon(options);
    expect(tagLookups).toBe(1);

    clock += 2 * 60 * 1000;
    await maybeCheckCodedbSoon(options);
    expect(tagLookups).toBe(2);
  });

  it.skipIf(process.platform === "win32")(
    "seeds from the bundle, reports it, and stops cleanly",
    () => {
      const dir = makeTempDir();
      const bundled = path.join(dir, "bundle", "codedb");
      writeStubBinary(bundled, "0.2.5866");
      const events: CodedbEvent[] = [];
      const updater = keepCodedbCurrent({
        autoInstall: true,
        bundledPath: bundled,
        checkIntervalMs: 60_000,
        initialDelayMs: 60_000,
        managedDir: managedDirIn(dir),
        onEvent: (event) => events.push(event),
        platform: PLATFORM,
      });

      // Seeding is synchronous, so the managed copy exists before any timer.
      updater.stop();
      updater.stop();

      expect(events).toStrictEqual([
        { from: null, to: "0.2.5866", type: "seeded" },
      ]);
      expect(
        readCodedbVersion(path.join(managedDirIn(dir), "codedb"))
      ).toStrictEqual([0, 2, 5866]);
    }
  );
});
