import fs from "node:fs";
import path from "node:path";

import type { MissionSpecFileDto } from "../protocol.ts";

/**
 * Worktree-local Mission spec/ticket files (`.agents/missions/<slug>/*.md`).
 *
 * Missions keep their spec as standardized Markdown on disk so `to-spec` /
 * `to-tickets` / `writing-plans` skills can write several files natively, and
 * so merging the Mission branch carries the spec to teammates. This module owns
 * the naming (`<projectId>:<slug>` → `<slug>`), the path guard used by the
 * Specify permission policy, and the disk listing behind
 * `GET /workspaces/:id/spec-files`.
 */

/** Directory (relative to a worktree root) that holds spec files for all Missions. */
const MISSIONS_ROOT_SEGMENTS = [".agents", "missions"] as const;

/** Marks `<slug>` placeholders in prompts and warnings. */
export const MISSION_SLUG_PLACEHOLDER = "<slug>";

/**
 * Root-level spec files that are shown first, in this priority order
 * (`Plan.md` / `plan.md` > `spec.md` > `README.md`).
 */
const ROOT_SPEC_PRIORITY: readonly string[] = ["plan.md", "spec.md", "readme.md"];

/** Mission slug as stored in a workspace id (`<projectId>:<slug>`). */
export const missionSlugFromId = (workspaceId: string): string => {
  const separatorAt = workspaceId.indexOf(":");
  return separatorAt === -1 ? workspaceId : workspaceId.slice(separatorAt + 1);
};

/** Worktree-relative directory holding one Mission's spec/ticket files. */
export const missionSpecDirRelative = (slug: string): string =>
  `${MISSIONS_ROOT_SEGMENTS.join("/")}/${slug}`;

const normalizePosix = (relativePath: string): string =>
  relativePath.split(path.sep).join("/").replace(/^\.\//u, "");

/**
 * True when `candidatePath` resolves inside
 * `<worktreePath>/.agents/missions/<missionSlug>/` and is a `.md` file.
 *
 * Specify may author spec/ticket Markdown there and nowhere else: empty paths,
 * `..` escapes, absolute escapes, `.git/**`, and `node_modules/**` are refused,
 * as is any file outside the Mission's own spec directory.
 */
export const isSpecifyEditablePath = (
  candidatePath: string,
  worktreePath: string,
  missionSlug: string,
): boolean => {
  const trimmed = candidatePath.trim();
  const slug = missionSlug.trim().toLowerCase();
  if (trimmed.length === 0 || slug.length === 0) {
    return false;
  }
  const resolvedRoot = path.resolve(worktreePath);
  const resolvedTarget = path.resolve(resolvedRoot, trimmed);
  const relRaw = path.relative(resolvedRoot, resolvedTarget);
  if (relRaw.length === 0 || relRaw.startsWith("..") || path.isAbsolute(relRaw)) {
    return false;
  }
  const rel = normalizePosix(relRaw).toLowerCase();
  if (
    rel === ".git" ||
    rel.startsWith(".git/") ||
    rel === "node_modules" ||
    rel.startsWith("node_modules/")
  ) {
    return false;
  }
  if (!rel.endsWith(".md")) {
    return false;
  }
  return rel.startsWith(`${missionSpecDirRelative(slug).toLowerCase()}/`);
};

/**
 * Priority of a spec file for listing: root-level `Plan.md` / `spec.md` /
 * `README.md` first, everything else (and nested files) after them.
 */
const rootSpecPriority = (relativePath: string): number => {
  if (relativePath.includes("/")) {
    return ROOT_SPEC_PRIORITY.length;
  }
  const index = ROOT_SPEC_PRIORITY.indexOf(relativePath.toLowerCase());
  return index === -1 ? ROOT_SPEC_PRIORITY.length : index;
};

const compareSpecFiles = (a: MissionSpecFileDto, b: MissionSpecFileDto): number => {
  const priorityDelta = rootSpecPriority(a.path) - rootSpecPriority(b.path);
  if (priorityDelta !== 0) {
    return priorityDelta;
  }
  if (a.path === b.path) {
    return 0;
  }
  return a.path < b.path ? -1 : 1;
};

/**
 * Lists the Markdown spec/ticket files of one Mission inside
 * `<worktreePath>/.agents/missions/<slug>/`.
 *
 * Missing directories yield `[]`; symlinks, hidden dotfiles/directories, and
 * non-`.md` files are skipped. Each `path` is POSIX-relative to the Mission
 * spec directory (`"Plan.md"`, `"spec.md"`, `"tickets/01-db.md"`).
 */
export const listMissionSpecFiles = (
  worktreePath: string,
  slug: string,
): readonly MissionSpecFileDto[] => {
  const specRoot = path.join(worktreePath, ...MISSIONS_ROOT_SEGMENTS, slug);
  let rootStat: fs.Stats;
  try {
    rootStat = fs.lstatSync(specRoot);
  } catch {
    return [];
  }
  if (!rootStat.isDirectory() || rootStat.isSymbolicLink()) {
    return [];
  }

  const files: MissionSpecFileDto[] = [];
  const walk = (absoluteDir: string, relativeDir: string): void => {
    let entries: readonly fs.Dirent[];
    try {
      entries = fs.readdirSync(absoluteDir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      if (entry.name.startsWith(".") || entry.isSymbolicLink()) {
        continue;
      }
      const relativePath = relativeDir.length === 0 ? entry.name : `${relativeDir}/${entry.name}`;
      const absolutePath = path.join(absoluteDir, entry.name);
      if (entry.isDirectory()) {
        walk(absolutePath, relativePath);
        continue;
      }
      if (!entry.isFile() || !entry.name.toLowerCase().endsWith(".md")) {
        continue;
      }
      let content: string;
      try {
        content = fs.readFileSync(absolutePath, "utf-8");
      } catch {
        continue;
      }
      files.push({ content, path: relativePath });
    }
  };
  walk(specRoot, "");
  return files.sort(compareSpecFiles);
};
