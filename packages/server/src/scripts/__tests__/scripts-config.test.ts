import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, expect, it } from "vite-plus/test";

import {
  parseScriptsConfig,
  readProjectConfigRaw,
  readScriptsConfig,
} from "../scripts-config.ts";

const makeDir = (): string => fs.mkdtempSync(path.join(os.tmpdir(), "scripts-config-"));

const writeConfig = (dir: string, file: string, json: string): void => {
  fs.mkdirSync(path.join(dir, ".agents"), { recursive: true });
  fs.writeFileSync(path.join(dir, ".agents", file), json);
};

describe("readProjectConfigRaw", () => {
  it("prefers .agents/sakti.json over .agents/scripts.json", () => {
    const dir = makeDir();
    writeConfig(dir, "scripts.json", '{"scripts": {"check": "bun check"}}');
    writeConfig(dir, "sakti.json", '{"scripts": {"check": "vp check"}}');
    expect(readProjectConfigRaw(dir)).toEqual({
      scripts: { check: "vp check" },
    });
  });

  it("falls back to .agents/scripts.json when only the old file exists", () => {
    const dir = makeDir();
    writeConfig(dir, "scripts.json", '{"scripts": {"check": "bun check"}}');
    expect(readProjectConfigRaw(dir)).toEqual({
      scripts: { check: "bun check" },
    });
  });

  it("returns null when neither file exists or both are malformed", () => {
    expect(readProjectConfigRaw(makeDir())).toBeNull();
    const dir = makeDir();
    writeConfig(dir, "sakti.json", "{ not json");
    expect(readProjectConfigRaw(dir)).toBeNull();
  });
});

describe("readScriptsConfig on the renamed file", () => {
  it("reads scripts from .agents/sakti.json", () => {
    const dir = makeDir();
    writeConfig(
      dir,
      "sakti.json",
      '{"scripts": [{"name": "check", "command": "bun run typecheck", "mode": "task", "cwd": "."}]}',
    );
    expect(readScriptsConfig(dir)).toEqual([
      {
        command: "bun run typecheck",
        cwd: ".",
        mode: "task",
        name: "check",
      },
    ]);
  });

  it("still reads scripts from the legacy .agents/scripts.json", () => {
    const dir = makeDir();
    writeConfig(dir, "scripts.json", '{"scripts": {"check": "pnpm check"}}');
    expect(parseScriptsConfig(readProjectConfigRaw(dir))).toEqual([
      { command: "pnpm check", name: "check" },
    ]);
  });
});
