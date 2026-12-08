import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { afterEach, describe, expect, it } from "vite-plus/test";

import { evaluatePhasePermission } from "../../mission/plan-whitelist.ts";
import type { PermissionPolicyMode } from "../../mission/plan-whitelist.ts";
import {
  CODEDB_GUARD_DISABLE_ENV,
  CODEDB_GUARD_SMALL_READ_BYTES,
  clearCodedbGuardCache,
  evaluateCodedbGuard,
} from "../codedb-guard.ts";

/**
 * Extensions `codedb` indexes. The injected probe uses them instead of
 * spawning a real `codedb outline`, mirroring the implementation's "non-code
 * files are not indexed" rule.
 */
const INDEXED_EXTENSIONS: ReadonlySet<string> = new Set([
  ".c",
  ".cpp",
  ".go",
  ".h",
  ".java",
  ".js",
  ".jsx",
  ".kt",
  ".mjs",
  ".py",
  ".rb",
  ".rs",
  ".sh",
  ".swift",
  ".ts",
  ".tsx",
  ".vue",
  ".zig",
]);

const tempDirs: string[] = [];

const writeFile = (filePath: string, content: string): void => {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  fs.writeFileSync(filePath, content);
};

/** A throwaway workspace: two small source files, one large, and docs. */
const makeWorkspace = (): string => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-codedb-guard-"));
  tempDirs.push(dir);
  writeFile(path.join(dir, "src/app.ts"), "export const answer = 42;\n");
  writeFile(path.join(dir, "src/deep/mod.ts"), "export {};\n");
  writeFile(
    path.join(dir, "src/big.ts"),
    `// ${"a".repeat(CODEDB_GUARD_SMALL_READ_BYTES)}\n`
  );
  writeFile(path.join(dir, "README.md"), "# readme\n");
  writeFile(path.join(dir, "data.json"), "{}\n");
  writeFile(path.join(dir, "notes.csv"), "a,b\n");
  return dir;
};

/** Stand-in for `codedb outline`: code files (and code dirs) are indexed. */
const isIndexedFile = (_cwd: string, targetPath: string): boolean => {
  let stat: fs.Stats;
  try {
    stat = fs.statSync(targetPath);
  } catch {
    return false;
  }
  if (stat.isDirectory()) {
    const entries = fs.readdirSync(targetPath, { recursive: true }) as string[];
    return entries.some((entry) =>
      INDEXED_EXTENSIONS.has(path.extname(entry).toLowerCase())
    );
  }
  return INDEXED_EXTENSIONS.has(path.extname(targetPath).toLowerCase());
};

const shellParams = (command: string) => ({
  toolCall: { kind: "execute", rawInput: { command }, toolName: "bash" },
});

const guardFor = (
  command: string,
  cwd: string,
  overrides: Record<string, unknown> = {}
) => ({
  codedbActive: true,
  command,
  cwd,
  isIndexedFile,
  kind: "execute",
  toolName: "bash",
  ...overrides,
});

afterEach(() => {
  clearCodedbGuardCache();
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir !== undefined) {
      fs.rmSync(dir, { force: true, recursive: true });
    }
  }
});

describe("evaluateCodedbGuard built-in search tools", () => {
  it("rejects built-in search tools with a codedb redirect", () => {
    for (const toolName of [
      "grep",
      "grep_search",
      "ripgrep",
      "find_by_name",
      "search_files",
      "codebase_search",
    ]) {
      const decision = evaluateCodedbGuard({ codedbActive: true, toolName });
      expect(decision.reject).toBe(true);
      expect(decision.allowAutoApprove).toBe(false);
      expect(decision.warning).toContain("codedb MCP");
      expect(decision.warning).toContain(CODEDB_GUARD_DISABLE_ENV);
    }
  });

  it("rejects an ACP `search` tool kind and never blocks file reads", () => {
    expect(
      evaluateCodedbGuard({ codedbActive: true, kind: "search" }).reject
    ).toBe(true);
    for (const toolName of ["read", "read_file", "view_file"]) {
      expect(
        evaluateCodedbGuard({ codedbActive: true, kind: "read", toolName })
      ).toEqual({
        allowAutoApprove: true,
      });
    }
  });

  it("is inert when codedb is not attached or the bypass flag is set", () => {
    expect(
      evaluateCodedbGuard({ codedbActive: false, toolName: "grep_search" })
    ).toEqual({
      allowAutoApprove: true,
    });
    expect(
      evaluateCodedbGuard({
        codedbActive: true,
        environment: { [CODEDB_GUARD_DISABLE_ENV]: "1" },
        toolName: "grep_search",
      })
    ).toEqual({ allowAutoApprove: true });
  });
});

describe("evaluateCodedbGuard shell execute", () => {
  it("rejects rg / grep / cat / head / tail / sed -n on indexed files", () => {
    const cwd = makeWorkspace();
    const commands = [
      "rg answer src/app.ts",
      "rg -n answer src",
      "grep -rn answer src/app.ts",
      "grep answer .",
      "egrep answer src/app.ts",
      "cat src/big.ts",
      "cat -n src/app.ts",
      "cat src/app.ts src/deep/mod.ts",
      "head -n 40 src/app.ts",
      "tail -n 5 src/app.ts",
      "sed -n '1,20p' src/app.ts",
      "cat src/app.ts | grep answer",
    ];
    for (const command of commands) {
      const decision = evaluateCodedbGuard(guardFor(command, cwd));
      expect(decision.reject, command).toBe(true);
      expect(decision.warning, command).toBe(
        "Use codedb MCP (context, explain, callpath, list_dir, outline) instead of shell grep/rg/cat on indexed source files. Set SAKTI_NO_CODEDB_GUARD=1 to bypass."
      );
    }
  });

  it("rejects a bare search that scans the indexed workspace root", () => {
    const cwd = makeWorkspace();
    expect(evaluateCodedbGuard(guardFor("rg answer", cwd)).reject).toBe(true);
    expect(evaluateCodedbGuard(guardFor("grep -rn answer", cwd)).reject).toBe(
      true
    );
  });

  it("rejects indexed targets behind env assignments and shell chains", () => {
    const cwd = makeWorkspace();
    expect(
      evaluateCodedbGuard(guardFor("FOO=bar rg answer src/app.ts", cwd)).reject
    ).toBe(true);
    expect(
      evaluateCodedbGuard(guardFor("npm test && rg answer src/app.ts", cwd))
        .reject
    ).toBe(true);
    expect(
      evaluateCodedbGuard(
        guardFor("cat README.md; rg answer src/deep/mod.ts", cwd)
      ).reject
    ).toBe(true);
  });

  it("exempts in-place edits, heredoc writes, pipe-only filters, and small reads", () => {
    const cwd = makeWorkspace();
    const allowed = [
      "sed -i 's/answer/value/' src/app.ts",
      "sed -i.bak -e 's/answer/value/' src/app.ts",
      "sed -Ei 's/answer/value/g' src/app.ts",
      "sed --in-place=.orig 's/answer/value/' src/app.ts",
      "cat > src/new.ts <<'EOF'\nexport const x = 1;\nEOF",
      "cat >> src/app.ts <<'EOF'\n// synthetic append\nEOF",
      "cat > src/new.ts <<'EOF'\nrg answer src/app.ts\nEOF",
      "echo hi | grep hi",
      "git log --oneline | grep fix",
      "git log --oneline | head -5",
      "cat src/app.ts",
      "grep answer README.md",
      "cat -n data.json",
      "cat notes.csv",
      "rg answer README.md data.json",
      "git status",
      "pnpm --filter @sakti-code/server test",
    ];
    for (const command of allowed) {
      expect(evaluateCodedbGuard(guardFor(command, cwd)), command).toEqual({
        allowAutoApprove: true,
      });
    }
  });

  it("ignores non-shell tool kinds and empty commands", () => {
    const cwd = makeWorkspace();
    expect(
      evaluateCodedbGuard(
        guardFor("rg answer src/app.ts", cwd, {
          kind: "edit",
          toolName: "edit_file",
        })
      )
    ).toEqual({ allowAutoApprove: true });
    expect(evaluateCodedbGuard(guardFor("", cwd)).allowAutoApprove).toBe(true);
  });

  it("bypasses everything when SAKTI_NO_CODEDB_GUARD=1 is set in the process env", () => {
    const cwd = makeWorkspace();
    const previous = process.env[CODEDB_GUARD_DISABLE_ENV];
    process.env[CODEDB_GUARD_DISABLE_ENV] = "1";
    try {
      expect(
        evaluateCodedbGuard({
          codedbActive: true,
          command: "rg answer src/app.ts",
          cwd,
          isIndexedFile,
          kind: "execute",
          toolName: "bash",
        })
      ).toEqual({ allowAutoApprove: true });
    } finally {
      if (previous === undefined) {
        Reflect.deleteProperty(process.env, CODEDB_GUARD_DISABLE_ENV);
      } else {
        process.env[CODEDB_GUARD_DISABLE_ENV] = previous;
      }
    }
  });
});

describe("evaluateCodedbGuard codedb outline probe", () => {
  it("uses `codedb outline` to separate indexed source from unindexed docs", () => {
    const cwd = makeWorkspace();
    clearCodedbGuardCache();
    const fakeCodedb = path.join(cwd, "fake-codedb.sh");
    writeFile(
      fakeCodedb,
      '#!/bin/sh\ncase "$2" in\n  *.ts) echo "fn app.ts"; exit 0 ;;\n  *) exit 1 ;;\nesac\n'
    );
    fs.chmodSync(fakeCodedb, 0o755);

    const probe = { codedbCommand: fakeCodedb, isIndexedFile: undefined };
    expect(
      evaluateCodedbGuard(guardFor("grep answer src/app.ts", cwd, probe)).reject
    ).toBe(true);
    expect(
      evaluateCodedbGuard(guardFor("grep answer README.md", cwd, probe))
    ).toEqual({
      allowAutoApprove: true,
    });
    expect(
      evaluateCodedbGuard(guardFor("rg answer src", cwd, probe)).reject
    ).toBe(true);
  });
});

/** `evaluatePhasePermission` for one phase and shell command. */
const decidePhase = (
  cwd: string,
  policyMode: PermissionPolicyMode,
  command: string,
  overrides: Record<string, unknown> = {}
) =>
  evaluatePhasePermission({
    codedbActive: true,
    cwd,
    isIndexedFile,
    params: shellParams(command),
    policyMode,
    projectRoot: cwd,
    ...overrides,
  });

describe("evaluatePhasePermission codedb guard", () => {
  it("enforces across plan, specify, verify, and unrestricted phases", () => {
    const cwd = makeWorkspace();
    const phases: readonly PermissionPolicyMode[] = [
      "plan",
      "specify",
      "verify",
      "unrestricted",
    ];
    for (const policyMode of phases) {
      const decision = decidePhase(cwd, policyMode, "rg answer src/app.ts");
      expect(decision.reject, policyMode).toBe(true);
      expect(decision.allowAutoApprove, policyMode).toBe(false);
    }
  });

  it("enforces built-in search tools in unrestricted Build / Worker phases", () => {
    const cwd = makeWorkspace();
    const decision = evaluatePhasePermission({
      codedbActive: true,
      cwd,
      params: { toolCall: { kind: "search", toolName: "grep_search" } },
      policyMode: "unrestricted",
      projectRoot: cwd,
    });
    expect(decision.reject).toBe(true);
  });

  it("leaves the guard off when the workspace has no codedb MCP server", () => {
    const cwd = makeWorkspace();
    expect(
      decidePhase(cwd, "unrestricted", "rg answer src/app.ts", {
        codedbActive: false,
      })
    ).toEqual({
      allowAutoApprove: true,
    });
    expect(decidePhase(cwd, "plan", "grep answer README.md")).toEqual({
      allowAutoApprove: true,
    });
  });

  it("keeps phase policy intact for allowed commands and read tools", () => {
    const cwd = makeWorkspace();
    expect(decidePhase(cwd, "unrestricted", "cat src/app.ts")).toEqual({
      allowAutoApprove: true,
    });
    expect(
      decidePhase(cwd, "unrestricted", "rg answer src/app.ts", {
        params: { toolCall: { kind: "read", toolName: "read_file" } },
      })
    ).toEqual({ allowAutoApprove: true });
    expect(decidePhase(cwd, "verify", "rg answer src/app.ts")).toMatchObject({
      reject: true,
    });
    expect(decidePhase(cwd, "plan", "git commit -m 'docs'")).toMatchObject({
      allowAutoApprove: false,
    });
  });
});
