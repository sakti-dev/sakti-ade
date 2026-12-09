import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, expect, it } from "vite-plus/test";

import { detectSetupCommand, runWorktreeSetup } from "../worktree-setup.ts";

const makeWorktree = (): string =>
  fs.mkdtempSync(path.join(os.tmpdir(), "worktree-setup-"));

const writeSaktiConfig = (dir: string, json: string): void => {
  fs.mkdirSync(path.join(dir, ".agents"), { recursive: true });
  fs.writeFileSync(path.join(dir, ".agents", "sakti.json"), json);
};

describe("detectSetupCommand", () => {
  it("prefers the worktreeSetup config entry over lockfiles", () => {
    const dir = makeWorktree();
    writeSaktiConfig(
      dir,
      '{"worktreeSetup": {"command": "echo hi", "cwd": "apps/web"}}',
    );
    fs.writeFileSync(path.join(dir, "bun.lock"), "");
    expect(detectSetupCommand(dir)).toEqual({
      command: "echo hi",
      cwd: "apps/web",
    });
  });

  it("falls back to the lockfile of the installed package manager", () => {
    const dir = makeWorktree();
    fs.writeFileSync(path.join(dir, "pnpm-lock.yaml"), "");
    expect(detectSetupCommand(dir)).toEqual({
      command: "pnpm install --frozen-lockfile",
      cwd: ".",
    });
  });

  it("returns null for a worktree with neither config nor lockfile", () => {
    expect(detectSetupCommand(makeWorktree())).toBeNull();
  });
});

describe("runWorktreeSetup", () => {
  it("skips without running anything when nothing is detected", async () => {
    const result = await runWorktreeSetup(makeWorktree());
    expect(result).toEqual({
      command: null,
      exitCode: null,
      ok: true,
      ran: false,
      tail: [],
    });
  });

  it("runs the detected command in the worktree and reports success", async () => {
    const dir = makeWorktree();
    fs.writeFileSync(path.join(dir, "bun.lock"), "");
    const calls: { command: string; cwd: string }[] = [];
    const result = await runWorktreeSetup(dir, {
      runCommand: async (command, cwd) => {
        calls.push({ command, cwd });
        return { exitCode: 0, tail: ["installed 42 packages"] };
      },
    });
    expect(result.ok).toBe(true);
    expect(result.command).toBe("bun install");
    expect(calls).toEqual([{ command: "bun install", cwd: dir }]);
  });

  it("joins the worktreeSetup cwd onto the worktree path", async () => {
    const dir = makeWorktree();
    writeSaktiConfig(
      dir,
      '{"worktreeSetup": {"command": "echo hi", "cwd": "apps/web"}}',
    );
    const calls: string[] = [];
    await runWorktreeSetup(dir, {
      runCommand: async (_command, cwd) => {
        calls.push(cwd);
        return { exitCode: 0, tail: [] };
      },
    });
    expect(calls).toEqual([path.join(dir, "apps", "web")]);
  });

  it("reports failure with the captured tail", async () => {
    const dir = makeWorktree();
    fs.writeFileSync(path.join(dir, "bun.lock"), "");
    const result = await runWorktreeSetup(dir, {
      runCommand: async () => ({
        exitCode: 1,
        tail: ["error: peer dep missing"],
      }),
    });
    expect(result.ok).toBe(false);
    expect(result.exitCode).toBe(1);
    expect(result.tail).toEqual(["error: peer dep missing"]);
  });

  it("surfaces a thrown runner as a failed run, never throwing", async () => {
    const dir = makeWorktree();
    fs.writeFileSync(path.join(dir, "bun.lock"), "");
    const result = await runWorktreeSetup(dir, {
      runCommand: async () => {
        throw new Error("spawn exploded");
      },
    });
    expect(result.ran).toBe(true);
    expect(result.ok).toBe(false);
    expect(result.tail[0]).toContain("spawn exploded");
  });

  it("runs a real command through the shell and captures its output tail", async () => {
    const dir = makeWorktree();
    writeSaktiConfig(
      dir,
      '{"worktreeSetup": "echo setup-ok-line && echo finished"}',
    );
    const result = await runWorktreeSetup(dir, { timeoutMs: 30_000 });
    expect(result).toEqual(
      expect.objectContaining({
        command: "echo setup-ok-line && echo finished",
        exitCode: 0,
        ok: true,
        ran: true,
      }),
    );
    expect(result.tail).toContain("setup-ok-line");
  });

  it("resolves a timed-out setup even when a grandchild holds the stdio pipes", async () => {
    const dir = makeWorktree();
    // Compound command: sh forks the first sleep (a grandchild holding the
    // stdio pipes) instead of exec'ing it, and stays alive for the second —
    // killing only the direct child would orphan the grandchild and `close`
    // would never fire.
    writeSaktiConfig(dir, '{"worktreeSetup": "sleep 60 && sleep 60"}');
    const result = await runWorktreeSetup(dir, { timeoutMs: 500 });
    expect(result.ran).toBe(true);
    expect(result.ok).toBe(false);
    expect(result.tail.some((line) => line.includes("timed out"))).toBe(true);
  });

  it("records the cause when the setup command fails to start", async () => {
    const dir = makeWorktree();
    writeSaktiConfig(
      dir,
      '{"worktreeSetup": {"command": "echo hi", "cwd": "no-such-dir"}}',
    );
    const result = await runWorktreeSetup(dir, { timeoutMs: 5_000 });
    expect(result.ran).toBe(true);
    expect(result.ok).toBe(false);
    expect(
      result.tail.some((line) => line.includes("failed to start")),
    ).toBe(true);
  });
});
