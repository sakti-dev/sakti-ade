import { createHash } from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
import { gzipSync } from "node:zlib";

import { Effect } from "effect";
import { afterEach, describe, expect, it } from "vite-plus/test";

import { antigravityDialect, vibeDialect } from "../acp-dialect.ts";
import {
  checkCompatibility,
  compareVersions,
  isVerifiedRegistryAgent,
  resolveRegistryAgentId,
} from "../harness-compatibility.ts";
import type {
  HarnessInstaller,
  ManagedInstallStatus,
  RegisteredProviderSpec,
} from "../harness-contracts.ts";
import { makeNoopHarnessInstaller } from "../harness-contracts.ts";
import type {
  CommandRunner,
  HarnessInstallerPlatform,
} from "../harness-installer.ts";
import { createHarnessInstaller } from "../harness-installer.ts";
import {
  runHarnessPreflight,
  verifyHarnessConnection,
} from "../harness-preflight.ts";
import {
  createHarnessRegistry,
  harnessBinaryCandidates,
  toHarnessEnvironment,
} from "../harness-registry.ts";

const MOCK_HARNESS_PATH = path.resolve(
  import.meta.dirname,
  "../mock-acp-harness.ts"
);

const PLATFORM: HarnessInstallerPlatform = { arch: "x86_64", os: "linux" };
const REGISTRY_URL = "https://registry.example/registry.json";
const BINARY_ARCHIVE_URL = "https://registry.example/vibe-acp.tar.gz";
const UV_BOOTSTRAP_URL = "https://registry.example/uv.tar.gz";

const run = <A>(effect: Effect.Effect<A, never>): Promise<A> =>
  Effect.runPromise(effect);

const tempDirs: string[] = [];

const makeTempDir = (prefix: string): string => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
};

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    fs.rmSync(dir, { force: true, recursive: true });
  }
});

/** Minimal ustar builder for test fixtures (files + symlinks). */
interface TarFixture {
  readonly name: string;
  readonly content?: Buffer;
  readonly linkname?: string;
  readonly typeflag?: "file" | "symlink";
  readonly mode?: number;
}

const octalField = (value: number, length: number): string =>
  value.toString(8).padStart(length - 1, "0");

const buildTar = (entries: readonly TarFixture[]): Buffer => {
  const chunks: Buffer[] = [];
  for (const entry of entries) {
    const header = Buffer.alloc(512);
    header.write(entry.name.slice(0, 100), 0, 100, "utf-8");
    header.write(octalField(entry.mode ?? 0o755, 8), 100, 8, "utf-8");
    header.write(octalField(0, 8), 108, 8, "utf-8");
    header.write(octalField(0, 8), 116, 8, "utf-8");
    const content = entry.content ?? Buffer.alloc(0);
    header.write(octalField(content.length, 12), 124, 12, "utf-8");
    header.write(octalField(0, 12), 136, 12, "utf-8");
    header.write("        ", 148, 8, "utf-8");
    header.write(entry.typeflag === "symlink" ? "2" : "0", 156, 1, "utf-8");
    if (entry.linkname !== undefined) {
      header.write(entry.linkname.slice(0, 100), 157, 100, "utf-8");
    }
    header.write("ustar\0", 257, 6, "utf-8");
    header.write("00", 263, 2, "utf-8");
    let checksum = 0;
    for (const byte of header) {
      checksum += byte;
    }
    header.write(
      `${checksum.toString(8).padStart(6, "0")}\0 `,
      148,
      8,
      "utf-8"
    );
    chunks.push(header, content);
    const padding = (512 - (content.length % 512)) % 512;
    chunks.push(Buffer.alloc(padding));
  }
  chunks.push(Buffer.alloc(1024));
  return Buffer.concat(chunks);
};

const sha256 = (bytes: Buffer): string =>
  createHash("sha256").update(bytes).digest("hex");

const shellScript = (dir: string, name: string, body: string): string => {
  fs.mkdirSync(dir, { recursive: true });
  const file = path.join(dir, name);
  fs.writeFileSync(file, `#!/bin/sh\n${body}\n`);
  fs.chmodSync(file, 0o755);
  return file;
};

/** Answers one JSON-RPC `initialize` response, then exits. */
const initializeOnlyScript = (dir: string, name: string): string =>
  shellScript(
    dir,
    name,
    [
      "read line",
      'printf \'%s\\n\' \'{"id":1,"jsonrpc":"2.0","result":{"protocolVersion":1}}\'',
    ].join("\n")
  );

describe("harness compatibility", () => {
  it("whitelists curated verified ACP registry agents", () => {
    for (const agentId of [
      "mistral-vibe",
      "vibe-acp",
      "claude-agent-acp",
      "codex-acp",
      "opencode",
      "kimi-cli",
      "antigravity-acp",
    ]) {
      expect(isVerifiedRegistryAgent(agentId)).toBe(true);
    }
    expect(isVerifiedRegistryAgent("totally-unknown-agent")).toBe(false);
    expect(resolveRegistryAgentId("vibe-acp")).toBe("mistral-vibe");
    expect(resolveRegistryAgentId("agy")).toBe("antigravity-acp");
    // Unknown ids pass through so custom registry agents still resolve.
    expect(resolveRegistryAgentId("custom-agent")).toBe("custom-agent");
  });

  it("compares dotted versions numerically", () => {
    expect(compareVersions("1.5.5", "1.10.0")).toBeLessThan(0);
    expect(compareVersions("1.10.0", "1.9.9")).toBeGreaterThan(0);
    expect(compareVersions("2.0.0", "2.0.0")).toBe(0);
    expect(compareVersions("1.5.5-beta", "1.5.5")).toBe(0);
  });

  it("blocks known-broken stderr signatures", () => {
    const brokenStderr = [
      "node: libstdc++.so.6: version `GLIBCXX_3.4.32' not found",
      "ModuleNotFoundError: No module named vibe_acp",
      "spawn vibe-acp ENOEXEC",
      "this build does not include the ACP server subcommand",
      "error: unknown subcommand `acp'",
      "SyntaxError: unexpected token",
    ];
    for (const stderr of brokenStderr) {
      expect(
        checkCompatibility({ harnessId: "vibe-acp", stderr })
      ).toStrictEqual({
        blocked: true,
        ok: false,
        reason: expect.any(String) as string,
      });
      expect(
        checkCompatibility({ harnessId: "vibe-acp", stderr }).blocked
      ).toBe(true);
    }
    expect(
      checkCompatibility({ harnessId: "vibe-acp", stderr: "some noise" })
    ).toStrictEqual({ blocked: false, ok: true });
  });

  it("rejects unsupported protocol versions and known-broken agent versions", () => {
    expect(
      checkCompatibility({
        harnessId: "vibe-acp",
        protocolVersion: 2,
      })
    ).toMatchObject({ blocked: true, ok: false });
    expect(
      checkCompatibility({
        harnessId: "vibe-acp",
        protocolVersion: 1,
      })
    ).toStrictEqual({ blocked: false, ok: true });
    // Antigravity below 1.5.5 lacks the resilient ACP behavior (ADR 0003).
    expect(
      checkCompatibility({
        agentVersion: "1.5.4",
        harnessId: "antigravity-acp",
      })
    ).toMatchObject({ blocked: true, ok: false });
    expect(
      checkCompatibility({
        agentVersion: "1.5.5",
        harnessId: "antigravity-acp",
      })
    ).toStrictEqual({ blocked: false, ok: true });
    expect(
      checkCompatibility({
        agentVersion: "3.2.1",
        harnessId: "mistral-vibe",
      })
    ).toStrictEqual({ blocked: false, ok: true });
  });
});

describe("harness preflight", () => {
  it("runs a real initialize round-trip through the mock harness", () => {
    const result = runHarnessPreflight(
      { args: [MOCK_HARNESS_PATH], command: process.execPath, id: "script" },
      { harnessId: "vibe-acp" }
    );
    expect(result.ok).toBe(true);
    expect(result.blocked).toBe(false);
    expect(result.protocolVersion).toBe(1);
  }, 30_000);

  it("captures the agent version reported by initialize", () => {
    const result = runHarnessPreflight(
      {
        args: [MOCK_HARNESS_PATH],
        command: process.execPath,
        env: { SAKTI_MOCK_HARNESS: "antigravity" },
        id: "script",
      },
      { harnessId: "antigravity" }
    );
    expect(result).toMatchObject({
      blocked: false,
      detectedVersion: "1.5.22",
      ok: true,
      protocolVersion: 1,
    });
  }, 30_000);

  it("blocks a candidate emitting a broken runtime stderr signature", () => {
    const dir = makeTempDir("sakti-preflight-");
    const broken = shellScript(
      dir,
      "vibe-acp",
      "echo 'libstdc++.so.6: version GLIBCXX_3.4.32 not found' >&2; exit 1"
    );
    const result = runHarnessPreflight(
      { args: [], command: broken, id: broken },
      { harnessId: "vibe-acp" }
    );
    expect(result.ok).toBe(false);
    expect(result.blocked).toBe(true);
    expect(result.reason).toContain("GLIBCXX");
  });

  it("verifies initialize plus an ephemeral session/new", () => {
    const result = verifyHarnessConnection(
      {
        args: [MOCK_HARNESS_PATH],
        command: process.execPath,
        env: { SAKTI_MOCK_HARNESS: "antigravity" },
        id: "script",
      },
      antigravityDialect,
      { harnessId: "antigravity" }
    );
    expect(result).toMatchObject({
      blocked: false,
      detectedVersion: "1.5.22",
      ok: true,
    });
  }, 30_000);

  it("fails verification when the harness cannot open a session", () => {
    const dir = makeTempDir("sakti-preflight-");
    const initializeOnly = initializeOnlyScript(dir, "agent");
    const result = verifyHarnessConnection(
      { args: [], command: initializeOnly, id: initializeOnly },
      vibeDialect,
      { harnessId: "vibe-acp" }
    );
    expect(result.ok).toBe(false);
    expect(result.reason).toBe("no session/new response");
  });
});

interface RegistryFixture {
  readonly archive: Buffer;
  readonly registry: unknown;
}

const buildRegistryFixture = (): RegistryFixture => {
  const archive = gzipSync(
    buildTar([
      {
        content: Buffer.from("#!/bin/sh\nexec vibe-acp real\n"),
        mode: 0o755,
        name: "vibe-acp",
      },
    ])
  );
  const registry = {
    version: "1.0.0",
    agents: [
      {
        description: "Mistral Vibe agent",
        distribution: {
          binary: {
            "linux-aarch64": {
              archive: "https://registry.example/vibe-acp-aarch64.tar.gz",
              cmd: "./vibe-acp",
              sha256: sha256(archive),
            },
            "linux-x86_64": {
              archive: BINARY_ARCHIVE_URL,
              cmd: "./vibe-acp",
              sha256: sha256(archive),
            },
          },
        },
        id: "mistral-vibe",
        name: "Mistral Vibe",
        version: "3.2.1",
      },
      {
        description: "Codex ACP wrapper",
        distribution: {
          npx: { package: "@agentclientprotocol/codex-acp@2.13.0" },
        },
        id: "codex-acp",
        name: "Codex",
        version: "2.13.0",
      },
      {
        description: "Kimi CLI",
        distribution: { uvx: { package: "kimi-cli", args: ["acp"] } },
        id: "kimi-cli",
        name: "Kimi CLI",
        version: "1.52.0",
      },
      {
        description: "No distribution at all",
        distribution: {},
        id: "plain-agent",
        name: "Plain",
        version: "0.1.0",
      },
    ],
  };
  return { archive, registry };
};

const makeFixtureFetch = (
  fixture: RegistryFixture,
  counts: { archive: number; registry: number; uv: number },
  options: { readonly failRegistry?: boolean } = {}
): typeof fetch =>
  ((input: RequestInfo | URL) => {
    const url = String(input);
    if (url === REGISTRY_URL) {
      counts.registry += 1;
      if (options.failRegistry === true) {
        return Promise.resolve(new Response("offline", { status: 503 }));
      }
      return Promise.resolve(Response.json(fixture.registry));
    }
    if (url === BINARY_ARCHIVE_URL) {
      counts.archive += 1;
      return Promise.resolve(new Response(new Uint8Array(fixture.archive)));
    }
    if (url === UV_BOOTSTRAP_URL) {
      counts.uv += 1;
      return Promise.resolve(
        new Response(
          new Uint8Array(
            gzipSync(
              buildTar([
                {
                  content: Buffer.from("#!/bin/sh\nexec uv real\n"),
                  mode: 0o755,
                  name: "uv-x86_64-unknown-linux-gnu/uv",
                },
              ])
            )
          )
        )
      );
    }
    return Promise.resolve(new Response("not found", { status: 404 }));
  }) as typeof fetch;
const providerSpec = (overrides: {
  readonly id: string;
  readonly registryAgentId?: string;
}): RegisteredProviderSpec => ({
  args: [],
  command: "vibe-acp",
  dialectId: "vibe-acp",
  id: overrides.id,
  installable: true,
  label: "Mistral Vibe",
  registryAgentId: overrides.registryAgentId ?? overrides.id,
  source: "registry",
  verified: true,
});

describe("managed harness installer", () => {
  it("searches the registry without installing anything", async () => {
    const root = makeTempDir("sakti-installer-");
    const fixture = buildRegistryFixture();
    const counts = { archive: 0, registry: 0, uv: 0 };
    const installer = createHarnessInstaller({
      fetchFn: makeFixtureFetch(fixture, counts),
      harnessesRoot: root,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
    });

    const agents = await run(installer.searchRegistry(undefined));
    expect(agents.map((agent) => agent.id)).toContain("mistral-vibe");
    const vibe = agents.find((agent) => agent.id === "mistral-vibe");
    expect(vibe).toMatchObject({
      distribution: "binary",
      installState: "not_installed",
      name: "Mistral Vibe",
      registered: false,
      verified: true,
    });
    const kimi = agents.find((agent) => agent.id === "kimi-cli");
    expect(kimi).toMatchObject({ distribution: "uvx", verified: true });
    expect(agents.find((agent) => agent.id === "plain-agent")).toBeUndefined();

    const filtered = await run(installer.searchRegistry("kimi"));
    expect(filtered.map((agent) => agent.id)).toStrictEqual(["kimi-cli"]);

    const registered = await run(
      installer.searchRegistry(undefined, new Set(["codex-acp"]))
    );
    expect(
      registered.find((agent) => agent.id === "codex-acp")?.registered
    ).toBe(true);

    const agent = await run(installer.getRegistryAgent("mistral-vibe"));
    expect(agent).toMatchObject({ id: "mistral-vibe", verified: true });
    expect(await run(installer.getRegistryAgent("missing-agent"))).toBeNull();

    // Explicit install only: nothing was installed by listing/searching.
    expect(counts.archive).toBe(0);
    expect(fs.readdirSync(root)).toStrictEqual(["_cache"]);
  });

  it("caches the registry with a TTL and falls back to the disk cache offline", async () => {
    const root = makeTempDir("sakti-installer-");
    const fixture = buildRegistryFixture();
    const counts = { archive: 0, registry: 0, uv: 0 };
    let clock = 1_000_000;
    const installer = createHarnessInstaller({
      fetchFn: makeFixtureFetch(fixture, counts),
      harnessesRoot: root,
      now: () => clock,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
    });

    await run(installer.searchRegistry(undefined));
    expect(counts.registry).toBe(1);
    await run(installer.searchRegistry(undefined));
    expect(counts.registry).toBe(1);

    // After the 5-minute TTL the registry is fetched again.
    clock += 5 * 60 * 1000 + 1;
    await run(installer.searchRegistry(undefined));
    expect(counts.registry).toBe(2);

    // A fresh installer instance reads the on-disk cache when offline.
    const offline = createHarnessInstaller({
      fetchFn: makeFixtureFetch(fixture, counts, { failRegistry: true }),
      harnessesRoot: root,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
    });
    const agents = await run(offline.searchRegistry(undefined));
    expect(agents.map((agent) => agent.id)).toContain("mistral-vibe");

    // With no cache at all, offline search degrades to an empty list.
    const emptyRoot = makeTempDir("sakti-installer-empty-");
    const noCache = createHarnessInstaller({
      fetchFn: makeFixtureFetch(fixture, counts, { failRegistry: true }),
      harnessesRoot: emptyRoot,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
    });
    expect(await run(noCache.searchRegistry(undefined))).toStrictEqual([]);
    expect(noCache.getManagedStatus("mistral-vibe")).toMatchObject({
      installable: false,
      installState: "not_applicable",
    });
  });

  it("installs a binary distribution with sha256 verification and a receipt", async () => {
    const root = makeTempDir("sakti-installer-");
    const fixture = buildRegistryFixture();
    const counts = { archive: 0, registry: 0, uv: 0 };
    const installer = createHarnessInstaller({
      fetchFn: makeFixtureFetch(fixture, counts),
      harnessesRoot: root,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
    });

    const progress: string[] = [];
    const result = await run(
      installer.install(providerSpec({ id: "mistral-vibe" }), (event) => {
        progress.push(event.installState);
      })
    );
    expect(result.ok).toBe(true);
    expect(progress).toStrictEqual(["installing", "installed"]);
    expect(result.status).toMatchObject({
      harnessId: "mistral-vibe",
      installState: "installed",
      managedVersion: "3.2.1",
    });

    const binaryPath = installer.getManagedBinaryPath("mistral-vibe");
    expect(binaryPath).not.toBeNull();
    expect(binaryPath).toContain(
      path.join("mistral-vibe", "3.2.1", "linux-x86_64", "vibe-acp")
    );
    expect(fs.existsSync(binaryPath as string)).toBe(true);

    // Receipt + atomic current pointer are on disk.
    const receipt = JSON.parse(
      fs.readFileSync(
        path.join(root, "mistral-vibe", "3.2.1", ".install-complete.json"),
        "utf-8"
      )
    ) as { readonly registryAgentId: string };
    expect(receipt.registryAgentId).toBe("mistral-vibe");
    expect(
      JSON.parse(
        fs.readFileSync(path.join(root, "mistral-vibe", "current"), "utf-8")
      )
    ).toStrictEqual({ version: "3.2.1" });

    // The registry DTO now reports the managed install.
    const agents = await run(installer.searchRegistry(undefined));
    expect(agents.find((agent) => agent.id === "mistral-vibe")).toMatchObject({
      installState: "installed",
    });
  });

  it("rejects a checksum mismatch and records the install error", async () => {
    const root = makeTempDir("sakti-installer-");
    const fixture = buildRegistryFixture();
    // Tamper with the published checksum for this platform.
    const tampered = fixture.registry as {
      readonly agents: readonly {
        readonly distribution: {
          readonly binary: Record<string, { sha256: string }>;
        };
      }[];
    };
    tampered.agents[0].distribution.binary["linux-x86_64"].sha256 = "0".repeat(
      64
    );
    const installer = createHarnessInstaller({
      fetchFn: makeFixtureFetch(fixture, { archive: 0, registry: 0, uv: 0 }),
      harnessesRoot: root,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
    });

    const result = await run(
      installer.install(providerSpec({ id: "mistral-vibe" }))
    );
    expect(result.ok).toBe(false);
    expect(result.error).toContain("checksum mismatch");
    expect(installer.getManagedStatus("mistral-vibe")).toMatchObject({
      installError: expect.stringContaining("checksum") as string,
      installState: "failed",
    });
    expect(installer.getManagedBinaryPath("mistral-vibe")).toBeNull();
  });

  it("rejects unsafe archive paths and escaping symlinks", async () => {
    const root = makeTempDir("sakti-installer-");

    const unsafeTar = gzipSync(
      buildTar([
        {
          content: Buffer.from("pwned"),
          name: "../escape",
        },
      ])
    );
    const unsafeFixture = {
      archive: unsafeTar,
      registry: {
        agents: [
          {
            description: "evil",
            distribution: {
              binary: {
                "linux-x86_64": {
                  archive: BINARY_ARCHIVE_URL,
                  cmd: "./escape",
                  sha256: sha256(unsafeTar),
                },
              },
            },
            id: "evil-agent",
            name: "Evil",
            version: "1.0.0",
          },
        ],
      },
    };
    const unsafeInstaller = createHarnessInstaller({
      fetchFn: makeFixtureFetch(unsafeFixture, {
        archive: 0,
        registry: 0,
        uv: 0,
      }),
      harnessesRoot: root,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
    });
    const unsafeResult = await run(
      unsafeInstaller.install(providerSpec({ id: "evil-agent" }))
    );
    expect(unsafeResult.ok).toBe(false);
    expect(unsafeResult.error).toContain("unsafe archive path");
    expect(fs.existsSync(path.join(root, "..", "escape"))).toBe(false);

    const symlinkTar = gzipSync(
      buildTar([
        { linkname: "../../../outside", name: "agent", typeflag: "symlink" },
      ])
    );
    const symlinkFixture = {
      archive: symlinkTar,
      registry: {
        agents: [
          {
            description: "evil",
            distribution: {
              binary: {
                "linux-x86_64": {
                  archive: BINARY_ARCHIVE_URL,
                  cmd: "./agent",
                  sha256: sha256(symlinkTar),
                },
              },
            },
            id: "evil-symlink",
            name: "Evil",
            version: "1.0.0",
          },
        ],
      },
    };
    const symlinkInstaller = createHarnessInstaller({
      fetchFn: makeFixtureFetch(symlinkFixture, {
        archive: 0,
        registry: 0,
        uv: 0,
      }),
      harnessesRoot: root,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
    });
    const symlinkResult = await run(
      symlinkInstaller.install(providerSpec({ id: "evil-symlink" }))
    );
    expect(symlinkResult.ok).toBe(false);
    expect(symlinkResult.error).toContain("symlink escapes");
  });

  it("installs npx distributions isolated under the harness root", async () => {
    const root = makeTempDir("sakti-installer-");
    const fixture = buildRegistryFixture();
    const commands: {
      readonly args: readonly string[];
      readonly command: string;
    }[] = [];
    const runner: CommandRunner = (command, args) => {
      commands.push({ args: [...args], command });
      if (command !== "npm") {
        return Promise.resolve({ code: 127, stderr: "not found", stdout: "" });
      }
      // args: install --prefix <dir> --no-save <pkg>@<version>
      const prefixDir = args[2] ?? "";
      const pkgDir = path.join(
        prefixDir,
        "node_modules",
        "@agentclientprotocol",
        "codex-acp"
      );
      fs.mkdirSync(pkgDir, { recursive: true });
      fs.writeFileSync(
        path.join(pkgDir, "package.json"),
        JSON.stringify({
          bin: { "codex-acp": "./bin/codex-acp.js" },
          name: "@agentclientprotocol/codex-acp",
        })
      );
      fs.mkdirSync(path.join(pkgDir, "bin"), { recursive: true });
      fs.writeFileSync(
        path.join(pkgDir, "bin", "codex-acp.js"),
        "#!/usr/bin/env node\n"
      );
      return Promise.resolve({ code: 0, stderr: "", stdout: "" });
    };
    const installer = createHarnessInstaller({
      commandRunner: runner,
      fetchFn: makeFixtureFetch(fixture, { archive: 0, registry: 0, uv: 0 }),
      harnessesRoot: root,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
    });

    const result = await run(
      installer.install(providerSpec({ id: "codex-acp" }))
    );
    expect(result.ok).toBe(true);
    expect(commands).toHaveLength(1);
    const [npmCommand] = commands;
    expect(npmCommand?.command).toBe("npm");
    expect(npmCommand?.args[0]).toBe("install");
    expect(npmCommand?.args[1]).toBe("--prefix");
    expect(npmCommand?.args[2]).toBe(
      path.join(root, "codex-acp", "2.13.0", "npm")
    );
    expect(npmCommand?.args[3]).toBe("--no-save");
    expect(npmCommand?.args[4]).toBe("@agentclientprotocol/codex-acp@2.13.0");

    const binaryPath = installer.getManagedBinaryPath("codex-acp");
    expect(binaryPath).toContain(
      path.join("codex-acp", "2.13.0", "npm", "node_modules")
    );
    expect(fs.existsSync(binaryPath as string)).toBe(true);
  });

  it("bootstraps a sha256-verified standalone uv for uvx distributions", async () => {
    const root = makeTempDir("sakti-installer-");
    const fixture = buildRegistryFixture();
    const counts = { archive: 0, registry: 0, uv: 0 };
    const commands: {
      readonly args: readonly string[];
      readonly command: string;
    }[] = [];
    const runner: CommandRunner = (command, args) => {
      commands.push({ args: [...args], command });
      if (command === "uv" && args[0] === "--version") {
        // Host uv is unavailable: force the standalone bootstrap.
        return Promise.resolve({
          code: 127,
          stderr: "uv: command not found",
          stdout: "",
        });
      }
      if (args[0] === "venv") {
        const venvDir = args[1] ?? "";
        fs.mkdirSync(path.join(venvDir, "bin"), { recursive: true });
        return Promise.resolve({ code: 0, stderr: "", stdout: "" });
      }
      if (args[0] === "pip") {
        // args: pip install --python <venv>/bin/python <pkg>==<version>
        const pythonPath = args[3] ?? "";
        fs.writeFileSync(
          path.join(path.dirname(pythonPath), "kimi-cli"),
          "#!/bin/sh\nexec kimi real\n",
          { mode: 0o755 }
        );
        return Promise.resolve({ code: 0, stderr: "", stdout: "" });
      }
      return Promise.resolve({
        code: 1,
        stderr: "unexpected command",
        stdout: "",
      });
    };
    const installer = createHarnessInstaller({
      commandRunner: runner,
      fetchFn: makeFixtureFetch(fixture, counts),
      harnessesRoot: root,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
      uvBootstrapUrlForPlatform: () => UV_BOOTSTRAP_URL,
    });

    const result = await run(
      installer.install(providerSpec({ id: "kimi-cli" }))
    );
    expect(result.ok).toBe(true);

    // Host uv was checked first, then the bootstrapped uv ran venv + pip.
    expect(counts.uv).toBe(1);
    const uvPath = commands.find(
      (entry) => entry.command !== "uv" && entry.command !== "npm"
    )?.command;
    expect(uvPath).toContain(path.join("_tools", "uv"));
    const pipCommand = commands.at(-1);
    expect(pipCommand?.args[0]).toBe("pip");
    expect(pipCommand?.args[1]).toBe("install");
    expect(pipCommand?.args.at(-1)).toBe("kimi-cli==1.52.0");

    const binaryPath = installer.getManagedBinaryPath("kimi-cli");
    expect(binaryPath).toContain(path.join("kimi-cli", "1.52.0", "python"));
    expect(fs.existsSync(binaryPath as string)).toBe(true);

    // A pinned bootstrap checksum that does not match fails the install.
    const pinnedRoot = makeTempDir("sakti-installer-pinned-");
    const pinned = createHarnessInstaller({
      commandRunner: runner,
      fetchFn: makeFixtureFetch(fixture, counts),
      harnessesRoot: pinnedRoot,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
      uvBootstrapChecksum: "deadbeef",
      uvBootstrapUrlForPlatform: () => UV_BOOTSTRAP_URL,
    });
    const pinnedResult = await run(
      pinned.install(providerSpec({ id: "kimi-cli" }))
    );
    expect(pinnedResult.ok).toBe(false);
    expect(pinnedResult.error).toContain("uv bootstrap checksum mismatch");
  });

  it("serializes concurrent installs of the same harness", async () => {
    const root = makeTempDir("sakti-installer-");
    const fixture = buildRegistryFixture();
    const runs: { readonly end: number; readonly start: number }[] = [];
    const runner: CommandRunner = async (command, args) => {
      if (command !== "npm") {
        return { code: 127, stderr: "unused", stdout: "" };
      }
      const start = Date.now();
      await sleep(40);
      runs.push({ end: Date.now(), start });
      const prefixDir = args[2] ?? "";
      const pkgDir = path.join(
        prefixDir,
        "node_modules",
        "@agentclientprotocol",
        "codex-acp"
      );
      fs.mkdirSync(path.join(pkgDir, "bin"), { recursive: true });
      fs.writeFileSync(
        path.join(pkgDir, "package.json"),
        JSON.stringify({
          bin: { "codex-acp": "./bin/codex-acp.js" },
          name: "@agentclientprotocol/codex-acp",
        })
      );
      fs.writeFileSync(path.join(pkgDir, "bin", "codex-acp.js"), "node");
      return { code: 0, stderr: "", stdout: "" };
    };
    const installer = createHarnessInstaller({
      commandRunner: runner,
      fetchFn: makeFixtureFetch(fixture, { archive: 0, registry: 0, uv: 0 }),
      harnessesRoot: root,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
    });

    const [first, second] = await Promise.all([
      run(installer.install(providerSpec({ id: "codex-acp" }))),
      run(installer.install(providerSpec({ id: "codex-acp" }))),
    ]);
    expect(first.ok).toBe(true);
    expect(second.ok).toBe(true);
    expect(runs).toHaveLength(2);
    const [runA, runB] = runs;
    expect(runB?.start).toBeGreaterThanOrEqual(runA?.end ?? 0);
  });

  it("maps the vibe-acp alias onto the mistral-vibe registry agent", async () => {
    const root = makeTempDir("sakti-installer-");
    const fixture = buildRegistryFixture();
    const installer = createHarnessInstaller({
      fetchFn: makeFixtureFetch(fixture, { archive: 0, registry: 0, uv: 0 }),
      harnessesRoot: root,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
    });

    const result = await run(
      installer.install(
        providerSpec({ id: "vibe-acp", registryAgentId: "vibe-acp" })
      )
    );
    expect(result.ok).toBe(true);
    expect(result.status.harnessId).toBe("vibe-acp");
    const receipt = JSON.parse(
      fs.readFileSync(
        path.join(root, "vibe-acp", "3.2.1", ".install-complete.json"),
        "utf-8"
      )
    ) as { readonly registryAgentId: string };
    expect(receipt.registryAgentId).toBe("mistral-vibe");
    expect(installer.getManagedStatus("vibe-acp").installState).toBe(
      "installed"
    );
    // The registry agent DTO reflects the alias install too.
    const agents = await run(installer.searchRegistry(undefined));
    expect(agents.find((agent) => agent.id === "mistral-vibe")).toMatchObject({
      installState: "installed",
    });
  });

  it("reports a failed status when the managed binary disappeared", async () => {
    const root = makeTempDir("sakti-installer-");
    const fixture = buildRegistryFixture();
    const installer = createHarnessInstaller({
      fetchFn: makeFixtureFetch(fixture, { archive: 0, registry: 0, uv: 0 }),
      harnessesRoot: root,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
    });
    await run(installer.install(providerSpec({ id: "mistral-vibe" })));
    const binaryPath = installer.getManagedBinaryPath("mistral-vibe");
    fs.rmSync(binaryPath as string);
    expect(installer.getManagedStatus("mistral-vibe")).toMatchObject({
      installState: "failed",
    });
    expect(installer.getManagedBinaryPath("mistral-vibe")).toBeNull();
  });

  it("uninstalls cleanly", async () => {
    const root = makeTempDir("sakti-installer-");
    const fixture = buildRegistryFixture();
    const installer = createHarnessInstaller({
      fetchFn: makeFixtureFetch(fixture, { archive: 0, registry: 0, uv: 0 }),
      harnessesRoot: root,
      platform: PLATFORM,
      registryUrl: REGISTRY_URL,
    });
    await run(installer.install(providerSpec({ id: "mistral-vibe" })));

    const status = await run(installer.uninstall("mistral-vibe"));
    expect(status).toMatchObject({
      harnessId: "mistral-vibe",
      installState: "not_installed",
    });
    expect(fs.existsSync(path.join(root, "mistral-vibe"))).toBe(false);
    expect(installer.getManagedBinaryPath("mistral-vibe")).toBeNull();
  });
});

describe("harness registry managed providers", () => {
  it("appends the managed path after host PATH candidates", () => {
    const candidates = harnessBinaryCandidates("vibe-acp", {
      environment: toHarnessEnvironment({
        PATH: ["/usr/bin", "/nix/store/broken/bin"].join(path.delimiter),
      }),
      homeDir: "/home/dev",
      managedPath: "/managed/root/vibe-acp/3.2.1/vibe-acp",
      override: "/custom/vibe-acp",
    });
    expect(candidates).toStrictEqual([
      "/custom/vibe-acp",
      "/home/dev/.local/bin/vibe-acp",
      "/home/dev/.nix-profile/bin/vibe-acp",
      "/usr/bin/vibe-acp",
      "/nix/store/broken/bin/vibe-acp",
      "/managed/root/vibe-acp/3.2.1/vibe-acp",
      "vibe-acp",
    ]);
  });

  it("falls through a broken PATH candidate to a working managed install", () => {
    const dir = makeTempDir("sakti-registry-");
    const brokenPath = shellScript(
      path.join(dir, "path-bin"),
      "vibe-acp",
      "exit 1"
    );
    const managedScript = initializeOnlyScript(
      path.join(dir, "managed"),
      "vibe-acp"
    );
    const managedStatus = {
      harnessId: "vibe-acp",
      installable: true,
      installError: null,
      installState: "installed",
      managedBinaryPath: managedScript,
      managedVersion: "3.2.1",
    } as const;
    const installer = {
      ...makeNoopHarnessInstaller(),
      getManagedBinaryPath: (harnessId: string) =>
        harnessId === "vibe-acp" ? managedScript : null,
      getManagedStatus: (harnessId: string) =>
        harnessId === "vibe-acp"
          ? managedStatus
          : makeNoopHarnessInstaller().getManagedStatus(harnessId),
    };

    const registry = createHarnessRegistry({
      environment: toHarnessEnvironment({
        PATH: path.join(dir, "path-bin"),
      }),
      homeDir: path.join(dir, "home"),
      installer,
    });

    const launch = registry.launch({ harnessId: "vibe-acp" });
    expect(launch.binaryPath).toBe(managedScript);
    expect(launch.unavailableReason).toBeUndefined();

    const [vibe] = registry.availability();
    expect(vibe).toMatchObject({
      activeSource: "managed",
      available: true,
      binaryPath: managedScript,
      detectedVersion: null,
      installState: "installed",
      managedBinaryPath: managedScript,
      managedVersion: "3.2.1",
      source: "builtin",
      verified: true,
    });
    expect(vibe?.skippedCandidates).toStrictEqual([
      {
        blocked: undefined,
        path: brokenPath,
        reason: expect.any(String) as string,
      },
    ]);
    // Probe cache: the second resolution does not re-spawn candidates.
    registry.availability();
    expect(vibe?.skippedCandidates).toHaveLength(1);
  });

  it("resolves registered providers alongside builtins", () => {
    const dir = makeTempDir("sakti-registry-");
    const customScript = initializeOnlyScript(
      path.join(dir, "custom"),
      "agent"
    );
    const provider: RegisteredProviderSpec = {
      args: [],
      command: customScript,
      dialectId: "vibe-acp",
      id: "my-agent",
      installable: false,
      label: "My Agent",
      registryAgentId: null,
      source: "custom",
      verified: false,
    };
    const registry = createHarnessRegistry({
      homeDir: path.join(dir, "home"),
      probe: () => ({ ok: true }),
      registeredProviders: [provider],
    });

    expect(registry.ids).toContain("my-agent");
    expect(registry.normalize("my-agent")).toBe("my-agent");
    expect(registry.normalize("unknown-id")).toBe("vibe-acp");
    const launched = registry.launch({ harnessId: "my-agent" });
    expect(launched.spec.command).toBe(customScript);
    expect(launched.dialect).toBe(vibeDialect);

    const entry = registry
      .availability()
      .find((harness) => harness.id === "my-agent");
    expect(entry).toMatchObject({
      available: true,
      installable: false,
      label: "My Agent",
      source: "custom",
      verified: false,
    });

    // Refresh replaces the provider set cleanly.
    registry.refreshRegisteredProviders?.([]);
    expect(registry.ids).not.toContain("my-agent");
    expect(registry.normalize("my-agent")).toBe("vibe-acp");
  });

  it("verifies a connection end-to-end and reports skipped candidates", () => {
    const dir = makeTempDir("sakti-registry-");
    const brokenPath = shellScript(
      path.join(dir, "override"),
      "vibe-acp",
      "exit 1"
    );

    const registry = createHarnessRegistry({
      binaryOverrides: { "vibe-acp": brokenPath },
      environment: toHarnessEnvironment({ PATH: "" }),
      homeDir: path.join(dir, "home"),
      probe: (spec) =>
        spec.command === brokenPath
          ? { ok: false, reason: "exited immediately" }
          : { ok: true },
    });

    const failed = registry.verify?.("vibe-acp");
    expect(failed).toMatchObject({
      activeSource: "override",
      binaryPath: brokenPath,
      harnessId: "vibe-acp",
      ok: false,
    });
    expect(failed?.skippedCandidates).toStrictEqual([
      { blocked: undefined, path: brokenPath, reason: "exited immediately" },
    ]);

    const workingRegistry = createHarnessRegistry({
      environment: toHarnessEnvironment({ PATH: "" }),
      harnessScriptPath: MOCK_HARNESS_PATH,
      homeDir: path.join(dir, "home"),
      probe: () => ({ ok: true }),
    });
    const verified = workingRegistry.verify?.("vibe-acp");
    expect(verified).toMatchObject({
      activeSource: "path",
      binaryPath: MOCK_HARNESS_PATH,
      harnessId: "vibe-acp",
      ok: true,
    });
    expect(verified?.detectedVersion).toBeNull();
  }, 30_000);

  it("re-resolves candidates after refreshManagedInstalls", () => {
    const dir = makeTempDir("sakti-registry-");
    const first = initializeOnlyScript(path.join(dir, "first"), "vibe-acp");
    const second = initializeOnlyScript(path.join(dir, "second"), "vibe-acp");
    let managedPath: string | null = first;
    const installer: HarnessInstaller = {
      ...makeNoopHarnessInstaller(),
      getManagedBinaryPath: () => managedPath,
      getManagedStatus: (): ManagedInstallStatus => ({
        harnessId: "vibe-acp",
        installable: true,
        installError: null,
        installState: "installed",
        managedBinaryPath: managedPath,
        managedVersion: "3.2.1",
      }),
    };
    const registry = createHarnessRegistry({
      environment: toHarnessEnvironment({ PATH: "" }),
      homeDir: path.join(dir, "home"),
      installer,
    });

    expect(registry.launch({ harnessId: "vibe-acp" }).binaryPath).toBe(first);
    managedPath = second;
    // Cached resolution keeps the stale managed path until refreshed.
    expect(registry.launch({ harnessId: "vibe-acp" }).binaryPath).toBe(first);
    registry.refreshManagedInstalls?.();
    expect(registry.launch({ harnessId: "vibe-acp" }).binaryPath).toBe(second);
  });
});
