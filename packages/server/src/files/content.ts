import fs from "node:fs";

import type { FileContentDto } from "../protocol.ts";

/**
 * Guarded text read for the read-only File tab. Binary and oversized files
 * return clean metadata instead of throwing, so the viewer can explain why a
 * file has no preview.
 */

const MAX_CONTENT_BYTES = 512_000;
const BINARY_SNIFF_BYTES = 8192;

const looksBinary = (buffer: Buffer): boolean =>
  buffer.subarray(0, BINARY_SNIFF_BYTES).includes(0);

const countLines = (content: string): number => {
  if (content.length === 0) {
    return 0;
  }
  const lines = content.split("\n");
  return content.endsWith("\n") ? lines.length - 1 : lines.length;
};

/** Returns `null` when the path is not a readable regular file. */
export const readWorkspaceFileContent = (
  absolutePath: string,
  relativePath: string
): FileContentDto | null => {
  let stat: fs.Stats;
  try {
    stat = fs.statSync(absolutePath);
  } catch {
    return null;
  }
  if (!stat.isFile()) {
    return null;
  }
  if (stat.size > MAX_CONTENT_BYTES) {
    return {
      absolutePath,
      binary: false,
      content: "",
      lineCount: 0,
      path: relativePath,
      size: stat.size,
      tooLarge: true,
    };
  }

  let buffer: Buffer;
  try {
    buffer = fs.readFileSync(absolutePath);
  } catch {
    return null;
  }
  if (looksBinary(buffer)) {
    return {
      absolutePath,
      binary: true,
      content: "",
      lineCount: 0,
      path: relativePath,
      size: stat.size,
      tooLarge: false,
    };
  }
  const content = buffer.toString("utf-8");
  return {
    absolutePath,
    binary: false,
    content,
    lineCount: countLines(content),
    path: relativePath,
    size: stat.size,
    tooLarge: false,
  };
};
