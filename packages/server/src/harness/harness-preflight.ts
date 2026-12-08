import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import type { AcpDialect, AcpFrameRecord } from "./acp-dialect.ts";
import {
  blockedStderrReason,
  checkCompatibility,
} from "./harness-compatibility.ts";
import type { HarnessPreflightResult } from "./harness-contracts.ts";
import type { HarnessLaunchSpec } from "./launch-spec.ts";

/**
 * Preflight probes for ACP harness candidates: a real `initialize`
 * round-trip (upgraded from `probeHarnessInitialize`) plus the deeper
 * **Verify Connection** check that also opens an ephemeral `session/new` in
 * a temp directory. Both run the structured compatibility rules.
 */

export const PROBE_TIMEOUT_MS = 8000;
const VERIFY_TIMEOUT_MS = 15_000;
const STDERR_TAIL_LINES = 2;

interface AcpResponseFrame {
  readonly id?: unknown;
  readonly error?: { readonly message?: unknown } | undefined;
  readonly result?: AcpFrameRecord | undefined;
}

const isRecord = (value: unknown): value is AcpFrameRecord =>
  typeof value === "object" && value !== null;

const readString = (record: AcpFrameRecord, key: string): string | null => {
  const value = record[key];
  return typeof value === "string" && value.length > 0 ? value : null;
};

/**
 * Parses newline-delimited JSON-RPC response frames, keyed by numeric id.
 * Non-JSON lines (banners, log output) are ignored.
 */
const parseResponseFrames = (stdout: string): Map<number, AcpResponseFrame> => {
  const frames = new Map<number, AcpResponseFrame>();
  for (const line of stdout.split("\n")) {
    const trimmed = line.trim();
    if (trimmed.length === 0) {
      continue;
    }
    let parsed: AcpResponseFrame;
    try {
      parsed = JSON.parse(trimmed) as AcpResponseFrame;
    } catch {
      continue;
    }
    if (typeof parsed.id === "number" && !frames.has(parsed.id)) {
      frames.set(parsed.id, parsed);
    }
  }
  return frames;
};

const initializeFrame = (clientCapabilities?: AcpFrameRecord): string =>
  JSON.stringify({
    id: 1,
    jsonrpc: "2.0",
    method: "initialize",
    params: {
      clientInfo: { name: "sakti-code", version: "0.1.0" },
      protocolVersion: 1,
      ...(clientCapabilities === undefined ? {} : { clientCapabilities }),
    },
  });

const sessionNewFrame = (cwd: string): string =>
  JSON.stringify({
    id: 2,
    jsonrpc: "2.0",
    method: "session/new",
    params: { cwd, mtime: new Date().toISOString() },
  });

const stderrTail = (stderr: string): string | undefined => {
  const lines = stderr
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.length > 0);
  return lines.length > 0
    ? lines.slice(-STDERR_TAIL_LINES).join(" | ")
    : undefined;
};

/** Everything one `initialize` probe learned about a candidate. */
export interface HarnessPreflightDetails {
  readonly ok: boolean;
  readonly blocked: boolean;
  readonly reason?: string | undefined;
  readonly agentName: string | null;
  readonly detectedVersion: string | null;
  readonly protocolVersion: number | null;
  readonly capabilities: AcpFrameRecord | null;
  readonly stderr: string;
}

const detailsFromFrame = (
  frame: AcpResponseFrame | undefined,
  stderr: string
): HarnessPreflightDetails => {
  const base = {
    agentName: null,
    capabilities: null,
    detectedVersion: null,
    protocolVersion: null,
    stderr,
  };
  if (frame === undefined) {
    const blockedReason = blockedStderrReason(stderr);
    return {
      ...base,
      blocked: blockedReason !== null,
      ok: false,
      reason: blockedReason ?? stderrTail(stderr) ?? "no initialize response",
    };
  }
  if (frame.error !== undefined) {
    const message =
      typeof frame.error.message === "string"
        ? frame.error.message
        : "initialize failed";
    const blockedReason = blockedStderrReason(stderr);
    return {
      ...base,
      blocked: blockedReason !== null,
      ok: false,
      reason: blockedReason ?? message,
    };
  }
  const result = isRecord(frame.result) ? frame.result : {};
  const agentInfo = isRecord(result.agentInfo) ? result.agentInfo : {};
  const capabilities = isRecord(result.agentCapabilities)
    ? result.agentCapabilities
    : null;
  const protocolVersion =
    typeof result.protocolVersion === "number" ? result.protocolVersion : null;
  return {
    ...base,
    agentName: readString(agentInfo, "name"),
    capabilities,
    detectedVersion: readString(agentInfo, "version"),
    blocked: false,
    ok: true,
    protocolVersion,
  };
};

const probeInitialize = (
  spec: HarnessLaunchSpec,
  options: {
    readonly timeoutMs: number;
    readonly clientCapabilities?: AcpFrameRecord | undefined;
  }
): HarnessPreflightDetails => {
  try {
    const result = spawnSync(spec.command, [...spec.args], {
      encoding: "utf-8",
      env: spec.env === undefined ? process.env : { ...spec.env },
      input: `${initializeFrame(options.clientCapabilities)}\n`,
      timeout: options.timeoutMs,
    });
    const stderr = result.stderr ?? "";
    if (result.error !== undefined && result.error !== null) {
      // Spawn errors (ENOENT, ENOEXEC, timeouts) still run the blocklist:
      // ENOEXEC and wrapper failures are known-broken signatures.
      const combined = `${result.error.message}\n${stderr}`;
      const blockedReason = blockedStderrReason(combined);
      return {
        agentName: null,
        blocked: blockedReason !== null,
        capabilities: null,
        detectedVersion: null,
        ok: false,
        protocolVersion: null,
        reason: blockedReason ?? result.error.message,
        stderr: combined,
      };
    }
    return detailsFromFrame(
      parseResponseFrames(result.stdout ?? "").get(1),
      stderr
    );
  } catch (error) {
    return {
      agentName: null,
      blocked: false,
      capabilities: null,
      detectedVersion: null,
      ok: false,
      protocolVersion: null,
      reason: error instanceof Error ? error.message : "probe failed",
      stderr: "",
    };
  }
};

export interface HarnessPreflightOptions {
  /** Harness/provider id for the compatibility rules (defaults to `spec.id`). */
  readonly harnessId?: string | undefined;
  readonly timeoutMs?: number | undefined;
  readonly clientCapabilities?: AcpFrameRecord | undefined;
}

/**
 * Spawns the candidate once, sends ACP `initialize` (`protocolVersion: 1`),
 * captures `agentInfo`, `protocolVersion`, `agentCapabilities`, and stderr,
 * then runs `checkCompatibility` on the response. This is the upgraded
 * `probeHarnessInitialize`: a candidate that answers but is blocked by the
 * compatibility rules (broken stderr signature, wrong protocol version,
 * known-broken agent version) fails with `blocked: true`.
 */
export const runHarnessPreflight = (
  spec: HarnessLaunchSpec,
  options: HarnessPreflightOptions = {}
): HarnessPreflightResult => {
  const details = probeInitialize(spec, {
    clientCapabilities: options.clientCapabilities,
    timeoutMs: options.timeoutMs ?? PROBE_TIMEOUT_MS,
  });
  if (!details.ok) {
    return {
      blocked: details.blocked,
      ok: false,
      ...(details.reason === undefined ? {} : { reason: details.reason }),
    };
  }
  const verdict = checkCompatibility({
    agentVersion: details.detectedVersion ?? undefined,
    capabilities: details.capabilities ?? undefined,
    harnessId: options.harnessId ?? spec.id,
    protocolVersion: details.protocolVersion,
    stderr: details.stderr,
  });
  if (!verdict.ok) {
    return {
      blocked: verdict.blocked,
      ok: false,
      ...(verdict.reason === undefined ? {} : { reason: verdict.reason }),
    };
  }
  return {
    blocked: false,
    ok: true,
    ...(details.detectedVersion === null
      ? {}
      : { detectedVersion: details.detectedVersion }),
    ...(details.protocolVersion === null
      ? {}
      : { protocolVersion: details.protocolVersion }),
  };
};

/**
 * Verifies the initialize half of the round-trip; `null` means the handshake
 * passed and the caller must still check `session/new`.
 */
const verifyInitialize = (
  frames: ReadonlyMap<number, AcpResponseFrame>,
  stderr: string,
  harnessId: string
): HarnessConnectionVerification | null => {
  const initialize = detailsFromFrame(frames.get(1), stderr);
  if (!initialize.ok) {
    return {
      blocked: initialize.blocked,
      detectedVersion: null,
      ok: false,
      ...(initialize.reason === undefined ? {} : { reason: initialize.reason }),
    };
  }
  const { detectedVersion } = initialize;
  const verdict = checkCompatibility({
    agentVersion: detectedVersion ?? undefined,
    capabilities: initialize.capabilities ?? undefined,
    harnessId,
    protocolVersion: initialize.protocolVersion,
    stderr,
  });
  if (!verdict.ok) {
    return {
      blocked: verdict.blocked,
      detectedVersion,
      ok: false,
      ...(verdict.reason === undefined ? {} : { reason: verdict.reason }),
    };
  }
  return null;
};

/** Result of the deep **Verify Connection** round-trip. */
export interface HarnessConnectionVerification {
  readonly ok: boolean;
  readonly blocked: boolean;
  readonly reason?: string | undefined;
  readonly detectedVersion: string | null;
  readonly protocolVersion?: number | undefined;
}

/** The failure verdict for a `session/new` that did not open a session. */
const sessionNewFailure = (
  detectedVersion: string | null,
  protocolVersion: number | null,
  reason: string
): HarnessConnectionVerification => ({
  blocked: false,
  detectedVersion,
  ok: false,
  ...(protocolVersion === null ? {} : { protocolVersion }),
  reason,
});

/**
 * Verifies a candidate end-to-end for **Verify Connection** requests: a real
 * `initialize` handshake *and* an ephemeral `session/new` opened in a temp
 * directory (cleaned up afterwards), so a binary that only answers
 * `initialize` but cannot open sessions is reported as broken. The dialect
 * contributes its `clientCapabilities` to the handshake.
 */
export const verifyHarnessConnection = (
  spec: HarnessLaunchSpec,
  dialect: AcpDialect,
  options: HarnessPreflightOptions = {}
): HarnessConnectionVerification => {
  let tempDir: string | null = null;
  try {
    tempDir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-verify-"));
    const result = spawnSync(spec.command, [...spec.args], {
      encoding: "utf-8",
      env: spec.env === undefined ? process.env : { ...spec.env },
      input: `${initializeFrame(dialect.clientCapabilities)}\n${sessionNewFrame(tempDir)}\n`,
      timeout: options.timeoutMs ?? VERIFY_TIMEOUT_MS,
    });
    const stderr = result.stderr ?? "";
    const harnessId = options.harnessId ?? spec.id;
    if (result.error !== undefined && result.error !== null) {
      const combined = `${result.error.message}\n${stderr}`;
      const blockedReason = blockedStderrReason(combined);
      return {
        blocked: blockedReason !== null,
        detectedVersion: null,
        ok: false,
        reason: blockedReason ?? result.error.message,
      };
    }
    const frames = parseResponseFrames(result.stdout ?? "");
    const initialize = detailsFromFrame(frames.get(1), stderr);
    const { detectedVersion, protocolVersion } = initialize;
    const reportedProtocolVersion =
      protocolVersion === null ? undefined : protocolVersion;
    const initializeFailure = verifyInitialize(frames, stderr, harnessId);
    if (initializeFailure !== null) {
      return initializeFailure;
    }
    const sessionNew = frames.get(2);
    if (sessionNew === undefined) {
      return sessionNewFailure(
        detectedVersion,
        protocolVersion,
        stderrTail(stderr) ?? "no session/new response"
      );
    }
    if (sessionNew.error !== undefined) {
      const message =
        typeof sessionNew.error.message === "string"
          ? sessionNew.error.message
          : "session/new failed";
      return sessionNewFailure(detectedVersion, protocolVersion, message);
    }
    return {
      blocked: false,
      detectedVersion,
      ok: true,
      ...(reportedProtocolVersion === undefined
        ? {}
        : { protocolVersion: reportedProtocolVersion }),
    };
  } catch (error) {
    return {
      blocked: false,
      detectedVersion: null,
      ok: false,
      reason: error instanceof Error ? error.message : "verify failed",
    };
  } finally {
    if (tempDir !== null) {
      fs.rmSync(tempDir, { force: true, recursive: true });
    }
  }
};
