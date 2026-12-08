import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { describe, expect, it } from "vite-plus/test";

import {
  ANTIGRAVITY_SIGN_IN_HINT,
  antigravityDialect,
  dialectForHarnessId,
  extractSecurityWarning,
  isRecoverableSessionLoss,
  mapHarnessError,
  vibeDialect,
} from "../harness/acp-dialect.ts";
import {
  createHarnessRegistry,
  harnessBinaryCandidates,
  probeHarnessInitialize,
  scrubAntigravityAcpEnvironment,
  toHarnessEnvironment,
} from "../harness/harness-registry.ts";
import {
  isHarnessScriptPath,
  resolveHarnessLaunchSpec,
} from "../harness/launch-spec.ts";

const MOCK_HARNESS_PATH = path.resolve(
  import.meta.dirname,
  "../harness/mock-acp-harness.ts"
);

describe("AcpDialect", () => {
  it("keeps vibe-acp and antigravity differences declarative", () => {
    expect(vibeDialect).toMatchObject({
      compactionUsageIsStale: false,
      id: "vibe-acp",
      instructionsDelivery: "first-turn-prefix",
      label: "Mistral Vibe",
      promptSteers: false,
      resumePreference: "load",
    });
    expect(antigravityDialect).toMatchObject({
      clientCapabilities: { elicitation: { form: {} } },
      compactionUsageIsStale: true,
      id: "antigravity",
      instructionsDelivery: "meta-append",
      label: "Antigravity",
      promptSteers: true,
      resumePreference: "resume",
    });
    expect(dialectForHarnessId("antigravity")).toBe(antigravityDialect);
    expect(dialectForHarnessId("unknown-harness")).toBe(vibeDialect);
    expect(dialectForHarnessId(null)).toBe(vibeDialect);
  });

  it("normalizes Antigravity tool keys onto canonical ACP fields", () => {
    const normalized = antigravityDialect.normalizeToolUpdate?.({
      kind: "execute",
      rawInput: { CommandLine: "pnpm test", Cwd: "/repo" },
      rawOutput: { combinedOutput: "ok", exit_code: 0 },
      sessionUpdate: "tool_call",
      toolCallId: "tool-1",
    });
    expect(normalized).toMatchObject({
      name: "execute",
      rawInput: { command: "pnpm test", cwd: "/repo" },
      rawOutput: { exitCode: 0, stdout: "ok" },
    });
    // snake_case and workingDir variants normalize the same way.
    expect(
      antigravityDialect.normalizeToolUpdate?.({
        rawInput: { WorkingDirectory: "/other", command_line: "ls" },
        rawOutput: { combined_output: "listing" },
        sessionUpdate: "tool_call",
      })
    ).toMatchObject({
      rawInput: { command: "ls", cwd: "/other" },
      rawOutput: { stdout: "listing" },
    });
    expect(vibeDialect.normalizeToolUpdate).toBeUndefined();
  });

  it("detects lost and poisoned agy sessions plus unauthenticated errors", () => {
    expect(antigravityDialect.sessionLost?.("Session not found") ?? false).toBe(
      true
    );
    expect(
      antigravityDialect.replacesPoisonedSession?.(
        "failed to construct executor: plan model not specified"
      ) ?? false
    ).toBe(true);
    expect(
      isRecoverableSessionLoss(
        antigravityDialect,
        "MODEL_PLACEHOLDER_GEMINI_FLASH"
      )
    ).toBe(true);
    expect(
      isRecoverableSessionLoss(
        antigravityDialect,
        "Corrupted thought signature"
      )
    ).toBe(true);
    expect(isRecoverableSessionLoss(antigravityDialect, "rate limited")).toBe(
      false
    );
    // vibe-acp has no session-loss dialect hooks.
    expect(isRecoverableSessionLoss(vibeDialect, "Session not found")).toBe(
      false
    );

    expect(
      mapHarnessError(antigravityDialect, {
        code: -32_000,
        message: "Authentication required",
      })
    ).toStrictEqual({
      message: ANTIGRAVITY_SIGN_IN_HINT,
      signInRequired: true,
    });
    expect(
      mapHarnessError(antigravityDialect, {
        message: "Authentication required",
      }).signInRequired
    ).toBe(true);
    expect(
      mapHarnessError(antigravityDialect, { message: "boom" }).message
    ).toBe("boom");
    expect(
      mapHarnessError(vibeDialect, { message: "boom" }).signInRequired
    ).toBe(false);
  });

  it("extracts _meta['agy.security.warning'] from permission payloads", () => {
    expect(
      extractSecurityWarning({
        _meta: { "agy.security.warning": "writes outside the workspace" },
      })
    ).toBe("writes outside the workspace");
    expect(
      extractSecurityWarning({
        toolCall: { _meta: { "agy.security.warning": "deletes files" } },
      })
    ).toBe("deletes files");
    expect(extractSecurityWarning({})).toBeUndefined();
  });
});

describe("harness registry", () => {
  it("scrubs Crashpad and unconfigured Google env vars for agy", () => {
    const scrubbed = scrubAntigravityAcpEnvironment({
      AGY_ACP_HOME: "/tmp/agy",
      CHROME_CRASHPAD_PIPE_NAME: "pipe",
      CLOUDSDK_CORE_PROJECT: "proj",
      GCLOUD_PROJECT: "proj",
      GEMINI_API_KEY: "key",
      GOOGLE_APPLICATION_CREDENTIALS: "/secrets.json",
      HOME: "/home/dev",
      PATH: "/usr/bin",
    });
    expect(scrubbed).toStrictEqual({
      AGY_CLI_DISABLE_AUTO_UPDATE: "true",
      HOME: "/home/dev",
      PATH: "/usr/bin",
    });
  });

  it("probes uv/nix install dirs before PATH entries", () => {
    const candidates = harnessBinaryCandidates("vibe-acp", {
      environment: toHarnessEnvironment({
        PATH: ["/usr/bin", "/nix/store/broken/bin"].join(path.delimiter),
      }),
      homeDir: "/home/dev",
      override: "/custom/vibe-acp",
    });
    expect(candidates.slice(0, 4)).toStrictEqual([
      "/custom/vibe-acp",
      "/home/dev/.local/bin/vibe-acp",
      "/home/dev/.nix-profile/bin/vibe-acp",
      "/usr/bin/vibe-acp",
    ]);
    // The bare name stays last so the spawner can still resolve it.
    expect(candidates.at(-1)).toBe("vibe-acp");
  });

  it("resolves script mode for both harnesses and injects the agy mock marker", () => {
    expect(isHarnessScriptPath(MOCK_HARNESS_PATH)).toBe(true);
    expect(isHarnessScriptPath("vibe-acp")).toBe(false);
    expect(
      resolveHarnessLaunchSpec(MOCK_HARNESS_PATH, { args: ["--flag"] })
    ).toStrictEqual({
      args: [MOCK_HARNESS_PATH, "--flag"],
      command: process.execPath,
      id: "script",
    });

    const registry = createHarnessRegistry({
      harnessScriptPath: MOCK_HARNESS_PATH,
      probe: () => ({ ok: true }),
    });
    expect(registry.scriptMode).toBe(true);
    const vibe = registry.launch({ harnessId: "vibe-acp" });
    expect(vibe.dialect).toBe(vibeDialect);
    expect(vibe.spec.env?.["SAKTI_MOCK_HARNESS"]).toBeUndefined();
    const agy = registry.launch({ harnessId: "antigravity" });
    expect(agy.dialect).toBe(antigravityDialect);
    expect(agy.spec.env?.["SAKTI_MOCK_HARNESS"]).toBe("antigravity");
    expect(agy.skippedPermissions).toBe(false);
    expect(agy.spec.args).not.toContain("--dangerously-skip-permissions");
  });

  it("adds --dangerously-skip-permissions only for agy full access", () => {
    const registry = createHarnessRegistry({
      harnessScriptPath: MOCK_HARNESS_PATH,
      probe: () => ({ ok: true }),
    });
    expect(
      registry.launch({
        harnessId: "antigravity",
        permissionMode: "full_access",
      }).skippedPermissions
    ).toBe(true);
    expect(
      registry.launch({
        harnessId: "antigravity",
        permissionMode: "full_access",
      }).spec.args
    ).toContain("--dangerously-skip-permissions");
    expect(
      registry.launch({
        harnessId: "antigravity",
        permissionMode: "accept_edits",
      }).skippedPermissions
    ).toBe(false);
    // vibe-acp never accepts the bypass flag.
    expect(
      registry.launch({ harnessId: "vibe-acp", permissionMode: "full_access" })
        .skippedPermissions
    ).toBe(false);
  });

  it("skips broken candidates that fail the initialize preflight", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-harness-"));
    const broken = path.join(dir, "vibe-acp");
    fs.writeFileSync(broken, "#!/bin/sh\nexit 1\n");
    fs.chmodSync(broken, 0o755);
    const probes: string[] = [];

    try {
      const registry = createHarnessRegistry({
        binaryOverrides: { "vibe-acp": broken },
        homeDir: path.join(dir, "home"),
        probe: (spec) => {
          probes.push(spec.command);
          // The real uv install answers initialize; the PATH entry does not.
          return spec.command.includes("working")
            ? { ok: true }
            : { ok: false, reason: "exited immediately" };
        },
      });
      const launch = registry.launch({ harnessId: "vibe-acp" });
      expect(probes[0]).toBe(broken);
      expect(probes.length).toBeGreaterThan(0);
      expect(launch.dialect).toBe(vibeDialect);
      // No candidate answered, so the first existing one is still launchable
      // and the reason is surfaced instead of silently picking another.
      expect(launch.unavailableReason).toBe("exited immediately");
    } finally {
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("preflights a working harness through a real initialize round-trip", () => {
    const result = probeHarnessInitialize({
      args: [MOCK_HARNESS_PATH],
      command: process.execPath,
      id: "script",
    });
    expect(result.ok).toBe(true);
  }, 30_000);

  it("reports per-harness availability, capabilities, and sign-in hints", () => {
    const registry = createHarnessRegistry({
      harnessScriptPath: MOCK_HARNESS_PATH,
      probe: (spec) =>
        spec.env?.["SAKTI_MOCK_HARNESS"] === "antigravity"
          ? { ok: false, reason: "Authentication required" }
          : { ok: true },
    });
    const availability = registry.availability();
    expect(availability.map((entry) => entry.id)).toStrictEqual([
      "vibe-acp",
      "antigravity",
    ]);
    const [vibe, agy] = availability;
    expect(vibe).toMatchObject({ available: true, promptSteers: false });
    expect(agy).toMatchObject({
      available: false,
      promptSteers: true,
      signInRequired: true,
      reason: ANTIGRAVITY_SIGN_IN_HINT,
    });
    expect(agy?.command).toBe("agy acp --disable-telemetry");
  });

  it("launches the real agy command line with a scrubbed environment", () => {
    const registry = createHarnessRegistry({
      environment: toHarnessEnvironment({
        CHROME_CRASHPAD_PIPE_NAME: "pipe",
        GEMINI_API_KEY: "leaked",
        HOME: "/home/dev",
        PATH: "/home/dev/.local/bin",
      }),
      homeDir: "/home/dev",
      probe: () => ({ ok: true }),
    });
    const launched = registry.launch({
      harnessId: "antigravity",
      permissionMode: "full_access",
    });
    expect(launched.spec.args).toStrictEqual([
      "acp",
      "--disable-telemetry",
      "--dangerously-skip-permissions",
    ]);
    expect(launched.spec.env).toStrictEqual({
      AGY_CLI_DISABLE_AUTO_UPDATE: "true",
      HOME: "/home/dev",
      // The managed `codedb` directory is appended last, never first.
      PATH: `/home/dev/.local/bin${path.delimiter}/home/dev/.sakti/tools/bin`,
    });
  });
});
