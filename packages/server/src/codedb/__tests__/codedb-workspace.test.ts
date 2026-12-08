import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { afterEach, describe, expect, it } from "vite-plus/test";

import type { CodedbOptions } from "../codedb-bundle.ts";
import { resolveCodedbBinary } from "../codedb-bundle.ts";
import {
  codedbMcpServerFor,
  countWorkspaceCodeFiles,
  MIN_REPO_CODE_FILES,
} from "../codedb-workspace.ts";

const NOTHING_INSTALLED: CodedbOptions = {
  bundledPath: null,
  environment: { PATH: "" },
};

const tempDirs: string[] = [];

const makeTempDir = (): string => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-codedb-ws-"));
  tempDirs.push(dir);
  return dir;
};

const writeFile = (filePath: string, content = ""): void => {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content);
};

/** Writes `count` TypeScript files into `dir`, one per index. */
const writeCodeFiles = (dir: string, count: number): void => {
  const names = Array.from({ length: count }, (_, index) => `mod-${index}.ts`);
  for (const name of names) {
    writeFile(path.join(dir, name), "export {};\n");
  }
};

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir !== undefined) {
      fs.rmSync(dir, { force: true, recursive: true });
    }
  }
});

describe("countWorkspaceCodeFiles", () => {
  it("counts a workspace smaller than the minimum without padding it", () => {
    const dir = makeTempDir();
    writeCodeFiles(dir, 3);

    expect(countWorkspaceCodeFiles(dir)).toBe(3);
    expect(countWorkspaceCodeFiles(dir)).toBeLessThan(MIN_REPO_CODE_FILES);
  });

  it("stops at the limit so a large repository costs one bounded walk", () => {
    const dir = makeTempDir();
    writeCodeFiles(dir, 12);

    expect(MIN_REPO_CODE_FILES).toBe(8);
    expect(countWorkspaceCodeFiles(dir)).toBe(MIN_REPO_CODE_FILES);
    expect(countWorkspaceCodeFiles(dir, 5)).toBe(5);
    expect(countWorkspaceCodeFiles(dir, 0)).toBe(0);
  });

  it("counts code files across nested directories", () => {
    const dir = makeTempDir();
    writeCodeFiles(path.join(dir, "src", "domains"), 4);
    writeCodeFiles(path.join(dir, "apps", "desktop"), 4);

    expect(countWorkspaceCodeFiles(dir)).toBe(MIN_REPO_CODE_FILES);
  });

  it("ignores documentation, data, and lockfiles", () => {
    const dir = makeTempDir();
    writeCodeFiles(dir, 2);
    const noise = [
      "README.md",
      "docs/guide.md",
      "package.json",
      "tsconfig.json",
      "pnpm-lock.yaml",
      "config.yml",
      "pyproject.toml",
      "data.csv",
      "notes.txt",
      "pnpm-lock.lock",
      "logo.png",
    ];
    for (const name of noise) {
      writeFile(path.join(dir, name), "not code\n");
    }

    expect(countWorkspaceCodeFiles(dir)).toBe(2);
  });

  it("skips node_modules, .git, and build output", () => {
    const dir = makeTempDir();
    writeCodeFiles(dir, 1);
    const excluded = [
      "node_modules",
      ".git",
      "dist",
      "out",
      "target",
      ".next",
      ".turbo",
    ];
    for (const name of excluded) {
      writeCodeFiles(path.join(dir, name, "pkg"), 8);
    }

    expect(countWorkspaceCodeFiles(dir)).toBe(1);
  });

  it("walks .agents even though it is hidden", () => {
    const dir = makeTempDir();
    writeCodeFiles(path.join(dir, ".agents", "scripts"), MIN_REPO_CODE_FILES);

    expect(countWorkspaceCodeFiles(dir)).toBe(MIN_REPO_CODE_FILES);
  });

  it("treats a missing workspace as an empty repository", () => {
    expect(
      countWorkspaceCodeFiles(path.join(makeTempDir(), "does-not-exist"))
    ).toBe(0);
  });
});

describe("codedbMcpServerFor", () => {
  const CODEDB_COMMAND = "/usr/local/bin/codedb";

  it("advertises codedb for a workspace that holds a repository", () => {
    const cwd = makeTempDir();
    writeCodeFiles(cwd, MIN_REPO_CODE_FILES);

    expect(
      codedbMcpServerFor({ codedbCommand: CODEDB_COMMAND, cwd })
    ).toStrictEqual({
      args: [cwd, "mcp"],
      command: CODEDB_COMMAND,
      name: "codedb",
      type: "stdio",
    });
  });

  it("stays off below the minimum even with a binary installed", () => {
    const cwd = makeTempDir();
    writeCodeFiles(cwd, MIN_REPO_CODE_FILES - 1);

    expect(
      codedbMcpServerFor({ codedbCommand: CODEDB_COMMAND, cwd })
    ).toBeUndefined();
  });

  it("stays off for a docs-only workspace", () => {
    const cwd = makeTempDir();
    const names = Array.from({ length: 12 }, (_, index) => `doc-${index}.md`);
    for (const name of names) {
      writeFile(path.join(cwd, name), "# docs\n");
    }

    expect(
      codedbMcpServerFor({ codedbCommand: CODEDB_COMMAND, cwd })
    ).toBeUndefined();
  });

  it("stays off when no codedb binary resolves", () => {
    const cwd = makeTempDir();
    writeCodeFiles(cwd, MIN_REPO_CODE_FILES);
    const options: CodedbOptions = {
      ...NOTHING_INSTALLED,
      managedDir: path.join(makeTempDir(), "bin"),
    };

    expect(resolveCodedbBinary(options)).toBeNull();
    expect(codedbMcpServerFor({ cwd, options })).toBeUndefined();
    expect(
      codedbMcpServerFor({ codedbCommand: "", cwd, options })
    ).toBeUndefined();
  });

  it.skipIf(process.platform === "win32")(
    "falls back to the managed binary when no command is given",
    () => {
      const cwd = makeTempDir();
      writeCodeFiles(cwd, MIN_REPO_CODE_FILES);
      const managedDir = path.join(makeTempDir(), "bin");
      const managed = path.join(managedDir, "codedb");
      writeFile(managed, "#!/bin/sh\nexit 0\n");
      fs.chmodSync(managed, 0o755);
      const options: CodedbOptions = {
        bundledPath: null,
        environment: { PATH: "" },
        managedDir,
      };

      expect(codedbMcpServerFor({ cwd, options })?.command).toBe(managed);
    }
  );
});
