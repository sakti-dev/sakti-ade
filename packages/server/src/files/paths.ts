import fs from "node:fs";
import path from "node:path";

/**
 * Workspace path containment. Every file route resolves a client-supplied
 * relative path against the workspace root and rejects anything that could
 * read outside it: `..` segments, absolute paths, and symlinks whose real
 * target escapes the root.
 */

export type ContainedPathFailure =
  | "invalid_path"
  | "escapes_workspace"
  | "outside_repository";

export type ContainedPathResult =
  | {
      readonly ok: true;
      /** Absolute path used for reads (symlinks in the final segment kept). */
      readonly absolutePath: string;
      /** Repository-relative path with forward slashes. */
      readonly relativePath: string;
    }
  | { readonly ok: false; readonly reason: ContainedPathFailure };

const WINDOWS_DRIVE_PATTERN = /^[A-Za-z]:[/\\]/u;

/** Real path when it exists, the nearest real ancestor otherwise. */
const realpathNearest = (candidate: string): string => {
  let current = candidate;
  for (;;) {
    try {
      return fs.realpathSync(current);
    } catch {
      const parent = path.dirname(current);
      if (parent === current) {
        return current;
      }
      current = parent;
    }
  }
};

const isInside = (root: string, candidate: string): boolean =>
  candidate === root || candidate.startsWith(`${root}${path.sep}`);

const toPosix = (relativePath: string): string =>
  relativePath.split(path.sep).join("/");

/**
 * Resolves `relPath` inside `root`. `ok: false` means the request must be
 * rejected with a 4xx instead of touching the filesystem.
 */
export const resolveContainedPath = (
  root: string,
  relPath: unknown
): ContainedPathResult => {
  if (typeof relPath !== "string" || relPath.length === 0) {
    return { ok: false, reason: "invalid_path" };
  }
  if (relPath.includes("\0")) {
    return { ok: false, reason: "invalid_path" };
  }
  if (path.isAbsolute(relPath) || WINDOWS_DRIVE_PATTERN.test(relPath)) {
    return { ok: false, reason: "escapes_workspace" };
  }

  const realRoot = realpathNearest(root);
  const normalized = path.normalize(relPath);
  if (normalized === ".." || normalized.startsWith(`..${path.sep}`)) {
    return { ok: false, reason: "escapes_workspace" };
  }

  const absolutePath = path.resolve(realRoot, normalized);
  if (!isInside(realRoot, absolutePath)) {
    return { ok: false, reason: "escapes_workspace" };
  }
  // A symlinked ancestor (or the file itself) may point outside the workspace
  // even though the lexical path looked contained.
  if (!isInside(realRoot, realpathNearest(absolutePath))) {
    return { ok: false, reason: "escapes_workspace" };
  }

  return {
    absolutePath,
    ok: true,
    relativePath: toPosix(path.relative(realRoot, absolutePath)),
  };
};

/** Codepoint ordering so listings stay stable across locales. */
export const compareWorkspacePaths = (left: string, right: string): number => {
  if (left === right) {
    return 0;
  }
  return left < right ? -1 : 1;
};
