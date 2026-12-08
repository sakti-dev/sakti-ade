import fs from "node:fs";
import path from "node:path";

import type { CodedbOptions } from "./codedb-bundle.ts";
import { resolveCodedbBinary } from "./codedb-bundle.ts";

/**
 * Per-workspace `codedb mcp` wiring.
 *
 * `codedb` indexes one repository at a time, so it is only worth a harness's
 * `session/new` when the workspace it will run in actually holds a repository.
 * A Plan or Worker pointed at an empty scratch directory gains nothing from the
 * tool and pays its startup cost, so [`codedbMcpServerFor`] returns `undefined`
 * unless [`countWorkspaceCodeFiles`] reaches [`MIN_REPO_CODE_FILES`].
 */

/** Below this many code files a workspace is too small to index. */
export const MIN_REPO_CODE_FILES = 8;

/**
 * Directories never descended into. `.git` and the build outputs are named
 * explicitly because they are the expensive ones; every other hidden
 * directory falls under the same rule below.
 */
const IGNORED_DIRECTORIES: ReadonlySet<string> = new Set([
  ".git",
  ".next",
  ".turbo",
  "dist",
  "node_modules",
  "out",
  "target",
]);

/** Hidden, but still worth walking: agent instructions live here. */
const ALLOWED_HIDDEN_DIRECTORIES: ReadonlySet<string> = new Set([".agents"]);

/**
 * Extensions `codedb` can index. Everything else — `.md`, `.json`, `.yaml`,
 * `.yml`, `.toml`, `.csv`, `.txt`, `.lock`, images, binaries — is skipped, so
 * a documentation folder never looks like a repository.
 */
const CODE_EXTENSIONS: ReadonlySet<string> = new Set([
  ".c",
  ".cjs",
  ".cpp",
  ".cs",
  ".go",
  ".h",
  ".hpp",
  ".java",
  ".js",
  ".jsx",
  ".kt",
  ".mjs",
  ".php",
  ".py",
  ".rb",
  ".rs",
  ".scala",
  ".sh",
  ".sql",
  ".svelte",
  ".swift",
  ".ts",
  ".tsx",
  ".vue",
  ".zig",
]);

const isCodeFile = (name: string): boolean =>
  CODE_EXTENSIONS.has(path.extname(name).toLowerCase());

/** Whether a directory name is out of bounds for the walk. */
const isSkippedDirectory = (name: string): boolean => {
  if (ALLOWED_HIDDEN_DIRECTORIES.has(name)) {
    return false;
  }
  return IGNORED_DIRECTORIES.has(name) || name.startsWith(".");
};

/**
 * Code files in `cwd`, counted breadth-first and abandoned as soon as `limit`
 * is reached, so a large repository costs about one directory listing instead
 * of a full walk. Unreadable directories count as empty, and symlinked
 * directories are not followed (they can loop back into the tree).
 */
export const countWorkspaceCodeFiles = (
  cwd: string,
  limit: number = MIN_REPO_CODE_FILES
): number => {
  if (limit <= 0) {
    return 0;
  }
  let count = 0;
  const pending: string[] = [cwd];
  while (pending.length > 0 && count < limit) {
    const dir = pending.shift();
    if (dir === undefined) {
      continue;
    }
    let entries: fs.Dirent[];
    try {
      entries = fs.readdirSync(dir, { withFileTypes: true });
    } catch {
      continue;
    }
    for (const entry of entries) {
      if (entry.isDirectory()) {
        if (!isSkippedDirectory(entry.name)) {
          pending.push(path.join(dir, entry.name));
        }
      } else if (entry.isFile() && isCodeFile(entry.name)) {
        count += 1;
      }
      if (count >= limit) {
        return count;
      }
    }
  }
  return count;
};

/** The `codedb` stdio entry a harness receives for a repository workspace. */
export interface CodedbMcpServer {
  readonly type: "stdio";
  readonly name: "codedb";
  readonly command: string;
  readonly args: readonly [string, "mcp"];
}

export interface CodedbMcpServerInput {
  /** Workspace root the harness will run in (`codedb <cwd> mcp`). */
  readonly cwd: string;
  /**
   * Resolved `codedb` binary. Omitted means "discover one on this machine",
   * which is also how the runtime hands each session its own resolution.
   */
  readonly codedbCommand?: string | undefined;
  /** Provisioner options; tests inject a temp home instead of `~/.sakti`. */
  readonly options?: CodedbOptions | undefined;
}

/**
 * `codedb mcp` for one workspace, or `undefined` when the workspace should not
 * get the tool: no `codedb` is installed, or there is no repository to index.
 */
export const codedbMcpServerFor = (
  input: CodedbMcpServerInput
): CodedbMcpServer | undefined => {
  const command =
    input.codedbCommand ?? resolveCodedbBinary(input.options)?.path;
  if (command === undefined || command.length === 0) {
    return undefined;
  }
  if (countWorkspaceCodeFiles(input.cwd) < MIN_REPO_CODE_FILES) {
    return undefined;
  }
  return {
    args: [input.cwd, "mcp"],
    command,
    name: "codedb",
    type: "stdio",
  };
};
