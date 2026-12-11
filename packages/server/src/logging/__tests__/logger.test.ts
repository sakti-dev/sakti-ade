import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { afterEach, describe, expect, it, vi } from "vite-plus/test";

import { initLogger, logFor, resetLogger } from "../logger.ts";

afterEach(() => {
  resetLogger();
  vi.restoreAllMocks();
});

describe("logFor fallback (logger not initialized)", () => {
  it("emits the legacy [scope] event format on console", () => {
    const calls: { readonly args: unknown[]; readonly level: string }[] = [];
    vi.spyOn(console, "log").mockImplementation((...args: unknown[]) => {
      calls.push({ args, level: "info" });
    });
    vi.spyOn(console, "error").mockImplementation((...args: unknown[]) => {
      calls.push({ args, level: "error" });
    });

    resetLogger();
    const log = logFor("chat-hub");
    log.info({ event: "session.opened", workspaceId: "w1" });
    log.error({ event: "launch.failed" });

    expect(calls).toHaveLength(2);
    expect(String(calls[0]?.args[0])).toBe("[chat-hub] session.opened");
    expect(calls[0]?.args[1]).toEqual({ workspaceId: "w1" });
    expect(String(calls[1]?.args[0])).toBe("[chat-hub] launch.failed");
    expect(calls[1]?.args).toHaveLength(1);
  });

  it("caches children per scope", () => {
    resetLogger();
    expect(logFor("dag-scheduler")).toBe(logFor("dag-scheduler"));
    expect(logFor("chat-hub")).not.toBe(logFor("dag-scheduler"));
  });
});

describe("initLogger (bound to a file)", () => {
  it("writes one parseable JSON object per line with scope, event, and level labels", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-logger-"));
    const filePath = path.join(dir, "server-test.ndjson");
    try {
      initLogger({ filePath });
      logFor("chat-hub").info({ event: "session.opened", workspaceId: "w1" });
      logFor("dag-scheduler").error({ event: "launch.failed", reason: "boom" });

      const lines = fs.readFileSync(filePath, "utf-8").trim().split("\n");
      expect(lines).toHaveLength(2);
      const first = JSON.parse(lines[0] ?? "{}") as Record<string, unknown>;
      const second = JSON.parse(lines[1] ?? "{}") as Record<string, unknown>;
      expect(first["scope"]).toBe("chat-hub");
      expect(first["event"]).toBe("session.opened");
      expect(first["level"]).toBe("info");
      expect(first["workspaceId"]).toBe("w1");
      expect(typeof first["time"]).toBe("string");
      expect(second["scope"]).toBe("dag-scheduler");
      expect(second["level"]).toBe("error");
      expect(second["reason"]).toBe("boom");
    } finally {
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });

  it("stops emitting on console once bound", () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-logger-"));
    const filePath = path.join(dir, "server-test.ndjson");
    const spy = vi.spyOn(console, "log").mockImplementation(() => {});
    try {
      initLogger({ filePath });
      logFor("chat-hub").info({ event: "session.opened" });
      expect(spy).not.toHaveBeenCalled();
    } finally {
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});
