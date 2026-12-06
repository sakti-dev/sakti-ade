/** Unified-diff line classification for the read-only **Diff** view. */

export type DiffLineKind = "add" | "context" | "hunk" | "meta" | "remove";

export interface DiffLine {
  readonly kind: DiffLineKind;
  readonly text: string;
}

const META_PREFIXES = [
  "diff ",
  "index ",
  "+++",
  "---",
  "new file mode",
  "deleted file mode",
  "old mode",
  "new mode",
  "similarity index",
  "rename from",
  "rename to",
  "Binary files",
  "\\ No newline",
];

const toMeta = (line: string): boolean =>
  META_PREFIXES.some((prefix) => line.startsWith(prefix));

/**
 * Splits a unified diff into renderable lines. `+`/`-` count as additions and
 * removals, `@@` stays a muted hunk header, and everything else is context.
 */
export const parseUnifiedDiff = (unified: string): readonly DiffLine[] => {
  const lines: DiffLine[] = [];
  for (const raw of unified.split("\n")) {
    if (raw.length === 0) {
      continue;
    }
    if (raw.startsWith("@@")) {
      lines.push({ kind: "hunk", text: raw });
      continue;
    }
    if (toMeta(raw)) {
      lines.push({ kind: "meta", text: raw });
      continue;
    }
    if (raw.startsWith("+")) {
      lines.push({ kind: "add", text: raw.slice(1) });
      continue;
    }
    if (raw.startsWith("-")) {
      lines.push({ kind: "remove", text: raw.slice(1) });
      continue;
    }
    lines.push({
      kind: "context",
      text: raw.startsWith(" ") ? raw.slice(1) : raw,
    });
  }
  return lines;
};
