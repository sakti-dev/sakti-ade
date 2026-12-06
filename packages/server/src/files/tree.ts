import fs from "node:fs";
import path from "node:path";

import type {
  FileGitFlag,
  FileTreeFileDto,
  FileTreeFolderDto,
} from "../protocol.ts";
import { isGitRepository, runGit } from "../worktree/git.ts";
import { compareWorkspacePaths } from "./paths.ts";

/**
 * Workspace file listing for the **Files** inspector. Git repositories list
 * `git ls-files` plus untracked, non-ignored files from `git status`; plain
 * folders fall back to a bounded directory walk so onboarding-less projects
 * still browse.
 */

const NUL = "\0";

/** Folders never listed by the non-git fallback walk. */
const IGNORED_DIRECTORIES: ReadonlySet<string> = new Set([
  ".git",
  ".turbo",
  "dist",
  "node_modules",
  "out",
]);

/** Bounded so a huge non-git folder cannot stall the inspector. */
const MAX_SCANNED_FILES = 5000;

export interface WorkspaceTree {
  readonly isGit: boolean;
  readonly files: readonly FileTreeFileDto[];
  readonly folders: readonly FileTreeFolderDto[];
}

const STATUS_PREFIX_LENGTH = 3;

/**
 * Maps a porcelain `XY` pair onto the single badge shown in the inspector.
 * Destructive and structural changes win over plain modification.
 */
export const gitFlagForStatus = (x: string, y: string): FileGitFlag => {
  if (x === "D" || y === "D") {
    return "D";
  }
  if (x === "R" || y === "R") {
    return "R";
  }
  if (x === "A" || y === "A") {
    return "A";
  }
  if (x === "?" || y === "?") {
    return "U";
  }
  return "M";
};

/**
 * Parses `git status --porcelain -z --untracked-files=all`. With `-z` a
 * rename reports `XY <new>\0<old>\0`, so the record following an `R`/`C`
 * status pair is the original path and must be skipped.
 */
export const parseStatusPorcelainZ = (
  raw: string
): readonly FileTreeFileDto[] => {
  const records = raw.split(NUL);
  const files: FileTreeFileDto[] = [];
  let index = 0;
  while (index < records.length) {
    const record = records[index] ?? "";
    index += 1;
    if (record.length < STATUS_PREFIX_LENGTH) {
      continue;
    }
    const x = record[0] ?? " ";
    const y = record[1] ?? " ";
    const filePath = record.slice(STATUS_PREFIX_LENGTH);
    if (x === "R" || x === "C" || y === "R" || y === "C") {
      // The original path of a rename/copy follows as a bare record.
      index += 1;
    }
    if (filePath.length > 0) {
      files.push({ path: filePath, status: gitFlagForStatus(x, y) });
    }
  }
  return files;
};

/** Directories of every listed file, decorated with changed-descendant counts. */
export const summarizeFolders = (
  files: readonly FileTreeFileDto[]
): readonly FileTreeFolderDto[] => {
  const directories = new Set<string>();
  const changed = new Map<string, number>();
  for (const file of files) {
    const segments = file.path.split("/");
    segments.pop();
    let prefix = "";
    for (const segment of segments) {
      prefix = prefix === "" ? segment : `${prefix}/${segment}`;
      directories.add(prefix);
      if (file.status !== null) {
        changed.set(prefix, (changed.get(prefix) ?? 0) + 1);
      }
    }
  }
  return [...directories].sort().map((directory) => ({
    changedCount: changed.get(directory) ?? 0,
    path: directory,
  }));
};

const listGitFiles = (root: string): readonly FileTreeFileDto[] | null => {
  const tracked = runGit(root, ["ls-files", "-z"]);
  if (!tracked.ok) {
    return null;
  }
  const status = runGit(root, [
    "status",
    "--porcelain",
    "-z",
    "--untracked-files=all",
  ]);
  const files = new Map<string, FileTreeFileDto>();
  for (const filePath of tracked.stdout.split(NUL)) {
    if (filePath.length > 0) {
      files.set(filePath, { path: filePath, status: null });
    }
  }
  // Untracked and modified entries decorate (or add to) the tracked list.
  for (const entry of status.ok ? parseStatusPorcelainZ(status.stdout) : []) {
    files.set(entry.path, entry);
  }
  return [...files.values()].sort((a, b) =>
    compareWorkspacePaths(a.path, b.path)
  );
};

const walkDirectory = (
  root: string,
  relative: string,
  collected: string[]
): void => {
  if (collected.length >= MAX_SCANNED_FILES) {
    return;
  }
  const absolute = relative === "" ? root : path.join(root, relative);
  let entries: fs.Dirent[];
  try {
    entries = fs.readdirSync(absolute, { withFileTypes: true });
  } catch {
    return;
  }
  for (const entry of entries) {
    if (collected.length >= MAX_SCANNED_FILES) {
      return;
    }
    const childRelative =
      relative === "" ? entry.name : `${relative}/${entry.name}`;
    if (entry.isDirectory()) {
      if (!IGNORED_DIRECTORIES.has(entry.name)) {
        walkDirectory(root, childRelative, collected);
      }
      continue;
    }
    if (entry.isFile()) {
      collected.push(childRelative);
    }
  }
};

const listDirectoryFiles = (root: string): readonly FileTreeFileDto[] => {
  const collected: string[] = [];
  walkDirectory(root, "", collected);
  return collected
    .sort(compareWorkspacePaths)
    .map((filePath) => ({ path: filePath, status: null }));
};

/** Lists a workspace directory, decorated with git status when available. */
export const readWorkspaceTree = (
  root: string,
  workspaceId: string
): {
  readonly workspaceId: string;
  readonly tree: WorkspaceTree;
} => {
  const gitFiles = isGitRepository(root) ? listGitFiles(root) : null;
  const isGit = gitFiles !== null;
  const files = gitFiles ?? listDirectoryFiles(root);
  return {
    tree: { files, folders: summarizeFolders(files), isGit },
    workspaceId,
  };
};
