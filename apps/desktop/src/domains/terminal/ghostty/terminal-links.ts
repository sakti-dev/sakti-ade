export type TerminalLinkKind = "url" | "path";

export interface TerminalLinkMatch {
  readonly kind: TerminalLinkKind;
  readonly text: string;
  readonly start: number;
  readonly end: number;
  readonly fallback?: { readonly text: string; readonly end: number };
}

export interface TerminalBufferLineLike {
  readonly isWrapped?: boolean;
  translateToString(trimRight?: boolean): string;
}

export interface WrappedTerminalLinkLineSegment {
  readonly bufferLineNumber: number;
  readonly text: string;
  readonly startIndex: number;
  readonly endIndex: number;
}

export interface WrappedTerminalLinkLine {
  readonly text: string;
  readonly segments: readonly WrappedTerminalLinkLineSegment[];
}

export const collectWrappedTerminalLinkLine = (
  row: number,
  getLine: (rowIndex: number) => TerminalBufferLineLike | null
): WrappedTerminalLinkLine => {
  const first = getLine(row);
  if (!first) {
    return { segments: [], text: "" };
  }
  const rows: Array<{ number: number; text: string }> = [
    { number: row, text: first.translateToString(true) },
  ];
  let cursor = row;
  while (cursor > 1) {
    const current = getLine(cursor);
    if (!current?.isWrapped) {
      break;
    }
    const prev = getLine(cursor - 1);
    if (!prev) {
      break;
    }
    rows.unshift({ number: cursor - 1, text: prev.translateToString(false) });
    cursor -= 1;
  }

  let offset = 0;
  const segments: WrappedTerminalLinkLineSegment[] = [];
  for (const item of rows) {
    const endIndex = offset + item.text.length;
    segments.push({
      bufferLineNumber: item.number,
      endIndex,
      startIndex: offset,
      text: item.text,
    });
    offset = endIndex;
  }
  return {
    segments,
    text: rows.map((item) => item.text).join(""),
  };
};

const URL_PATTERN = /\bhttps?:\/\/[^\s"'<>()[\]]+/gu;

export const extractTerminalLinks = (text: string): TerminalLinkMatch[] => {
  const matches: TerminalLinkMatch[] = [];
  for (const match of text.matchAll(URL_PATTERN)) {
    if (match.index === undefined) {
      continue;
    }
    const raw = match[0].replace(/[.,;:!?]+$/u, "");
    matches.push({
      end: match.index + raw.length,
      kind: "url",
      start: match.index,
      text: raw,
    });
  }
  return matches;
};
