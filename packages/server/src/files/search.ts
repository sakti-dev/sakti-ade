import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

import type {
  FileSearchGroupDto,
  FileSearchMatchDto,
  FileSearchResultDto,
} from "../protocol.ts";
import { compareWorkspacePaths } from "./paths.ts";
import { readWorkspaceTree } from "./tree.ts";

/**
 * `Contents` search. Ripgrep does the heavy lifting (`rg --json`, respecting
 * `.gitignore`); a bounded literal scan keeps search working in minimal
 * environments where `rg` is not installed.
 */

const RG_TIMEOUT_MS = 5000;
const MAX_GROUPS = 200;
const MAX_MATCHES_PER_FILE = 20;
const MAX_TOTAL_MATCHES = 400;
const PREVIEW_MAX_CHARS = 200;
const SCAN_MAX_FILE_BYTES = 262_144;
const BINARY_SNIFF_BYTES = 8192;

interface RgSubmatch {
  readonly start: number;
}

interface RgText {
  readonly text?: string;
}

interface RgMatchData {
  readonly path?: RgText;
  readonly lines?: RgText;
  readonly line_number?: number;
  readonly submatches?: readonly RgSubmatch[];
}

interface RgRecord {
  readonly type?: string;
  readonly data?: RgMatchData;
}

const truncatePreview = (line: string): string => {
  // Ripgrep keeps the trailing newline in `lines.text`.
  const trimmed = line.replace(/[\r\n]+$/u, "");
  return trimmed.length > PREVIEW_MAX_CHARS
    ? `${trimmed.slice(0, PREVIEW_MAX_CHARS)}…`
    : trimmed;
};

/** Runs ripgrep in `root`; `null` when the binary is unavailable. */
const runRipgrep = (root: string, query: string): string | null => {
  try {
    return execFileSync(
      "rg",
      [
        "--json",
        "--fixed-strings",
        "--max-columns",
        "400",
        "--max-columns-preview",
        "-e",
        query,
        "--",
        ".",
      ],
      {
        cwd: root,
        encoding: "utf-8",
        maxBuffer: 8 * 1024 * 1024,
        stdio: ["ignore", "pipe", "pipe"],
        timeout: RG_TIMEOUT_MS,
      }
    );
  } catch (error) {
    const failure = error as {
      readonly code?: string;
      readonly stdout?: string | Buffer;
    };
    // Exit code 1 means "no matches": still a usable (empty) result.
    if (failure.code === "ENOENT") {
      return null;
    }
    if (typeof failure.stdout === "string") {
      return failure.stdout;
    }
    if (Buffer.isBuffer(failure.stdout)) {
      return failure.stdout.toString("utf-8");
    }
    return "";
  }
};

const toGroupPath = (raw: string): string =>
  raw.startsWith("./") ? raw.slice(2) : raw;

/** Groups `rg --json` match records into per-file hit lists. */
export const parseRipgrepJson = (
  raw: string
): {
  readonly groups: readonly FileSearchGroupDto[];
  readonly truncated: boolean;
} => {
  const byPath = new Map<string, FileSearchMatchDto[]>();
  let truncated = false;
  let total = 0;
  for (const line of raw.split("\n")) {
    if (line.length === 0) {
      continue;
    }
    let record: RgRecord;
    try {
      record = JSON.parse(line) as RgRecord;
    } catch {
      continue;
    }
    if (record.type !== "match" || record.data === undefined) {
      continue;
    }
    const data = record.data;
    const filePath = data.path?.text;
    const lineNumber = data.line_number;
    if (filePath === undefined || lineNumber === undefined) {
      continue;
    }
    const groupPath = toGroupPath(filePath);
    const existing = byPath.get(groupPath);
    if (existing === undefined && byPath.size >= MAX_GROUPS) {
      truncated = true;
      continue;
    }
    if (existing !== undefined && existing.length >= MAX_MATCHES_PER_FILE) {
      truncated = true;
      continue;
    }
    if (total >= MAX_TOTAL_MATCHES) {
      truncated = true;
      continue;
    }
    const match: FileSearchMatchDto = {
      column: (data.submatches?.[0]?.start ?? 0) + 1,
      line: lineNumber,
      preview: truncatePreview(data.lines?.text ?? ""),
    };
    total += 1;
    if (existing === undefined) {
      byPath.set(groupPath, [match]);
    } else {
      existing.push(match);
    }
  }
  const groups = [...byPath.entries()]
    .map(([groupPath, matches]) => ({ matches, path: groupPath }))
    .sort((a, b) => compareWorkspacePaths(a.path, b.path));
  return { groups, truncated };
};

const looksBinary = (buffer: Buffer): boolean =>
  buffer.subarray(0, BINARY_SNIFF_BYTES).includes(0);

/** Literal, case-sensitive scan used when `rg` is not installed. */
const scanWorkspace = (
  root: string,
  query: string
): {
  readonly groups: readonly FileSearchGroupDto[];
  readonly truncated: boolean;
} => {
  const byPath = new Map<string, FileSearchMatchDto[]>();
  let truncated = false;
  let total = 0;
  for (const file of readWorkspaceTree(root, "").tree.files) {
    if (byPath.size >= MAX_GROUPS || total >= MAX_TOTAL_MATCHES) {
      truncated = true;
      break;
    }
    const absolute = path.join(root, file.path);
    let buffer: Buffer;
    try {
      const stat = fs.statSync(absolute);
      if (!stat.isFile() || stat.size > SCAN_MAX_FILE_BYTES) {
        continue;
      }
      buffer = fs.readFileSync(absolute);
    } catch {
      continue;
    }
    if (looksBinary(buffer)) {
      continue;
    }
    const matches: FileSearchMatchDto[] = [];
    const lines = buffer.toString("utf-8").split("\n");
    for (const [index, line] of lines.entries()) {
      const column = line.indexOf(query);
      if (column < 0) {
        continue;
      }
      if (
        matches.length >= MAX_MATCHES_PER_FILE ||
        total >= MAX_TOTAL_MATCHES
      ) {
        truncated = true;
        break;
      }
      matches.push({
        column: column + 1,
        line: index + 1,
        preview: truncatePreview(line),
      });
      total += 1;
    }
    if (matches.length > 0) {
      byPath.set(file.path, matches);
    }
  }
  const groups = [...byPath.entries()]
    .map(([groupPath, matches]) => ({ matches, path: groupPath }))
    .sort((a, b) => compareWorkspacePaths(a.path, b.path));
  return { groups, truncated };
};

/** Searches a workspace directory for `query` (`GET .../files/search`). */
export const searchWorkspaceFiles = (
  root: string,
  workspaceId: string,
  query: string
): FileSearchResultDto => {
  const trimmed = query.trim();
  if (trimmed.length === 0) {
    return { groups: [], query: trimmed, truncated: false, workspaceId };
  }
  const ripgrep = runRipgrep(root, trimmed);
  const result =
    ripgrep === null ? scanWorkspace(root, trimmed) : parseRipgrepJson(ripgrep);
  return { ...result, query: trimmed, workspaceId };
};
