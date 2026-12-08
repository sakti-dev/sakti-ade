import { spawnSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

import { resolveCodedbBinary } from "./codedb-bundle.ts";
import {
  MIN_REPO_CODE_FILES,
  countWorkspaceCodeFiles,
} from "./codedb-workspace.ts";

/**
 * All-phase `codedb` guard for ACP `session/request_permission`.
 *
 * Once `codedb` MCP is attached to a workspace the agent should orient itself
 * through `context` / `explain` / `callpath` / `list_dir` / `outline` instead
 * of shelling out to `rg`, `grep`, or `cat` — those dump raw lines, ignore the
 * symbol graph, and burn tokens. This guard rejects the shell and built-in
 * search shapes that duplicate `codedb`, on **every** lifecycle phase (Plan,
 * Specify, Verify, and unrestricted Build / Work Slice work), which the
 * phase-editability policy alone cannot do.
 *
 * The exemptions mirror `codedb_guard_scope.zig`: an in-place `sed -i` edit
 * writes a file without reading one, a `cat > file <<'EOF'` heredoc writes
 * only, a pipe-only filter (`git log | grep foo`) has no file operand to
 * redirect, a whole-file `cat` of a small file returns no more than
 * `read_file` would, and anything `codedb` does not index (`.md`, `.json`,
 * generated output, `node_modules`) is not the guard's business.
 */

/** Setting this to `1` leaves the guard inert (user preference / tests). */
export const CODEDB_GUARD_DISABLE_ENV = "SAKTI_NO_CODEDB_GUARD";

/** Bound on one `codedb outline <path>` index probe. */
export const CODEDB_OUTLINE_TIMEOUT_MS = 2000;

/** Whole-file reads up to this size pass; larger ones belong to `codedb`. */
export const CODEDB_GUARD_SMALL_READ_BYTES = 65_536;

/** Upper bound on memoized `codedb outline` probes. */
const MAX_OUTLINE_CACHE_ENTRIES = 2048;

/** The redirect a blocked shell search or built-in search tool receives. */
export const CODEDB_SHELL_GUARD_WARNING =
  "Use codedb MCP (context, explain, callpath, list_dir, outline) instead of shell grep/rg/cat on indexed source files. Set SAKTI_NO_CODEDB_GUARD=1 to bypass.";

export interface CodedbGuardDecision {
  readonly allowAutoApprove: boolean;
  /** When true, reject the permission request outright without user prompt. */
  readonly reject?: boolean | undefined;
  readonly warning?: string | undefined;
}

export interface CodedbGuardInput {
  /** Whether `codedb mcp` is attached to this workspace right now. */
  readonly codedbActive: boolean;
  /** ACP tool kind (`search`, `execute`, `read`, `edit`, ...), any casing. */
  readonly kind?: string | undefined;
  /** ACP/built-in tool name (`grep_search`, `bash`, `read_file`, ...). */
  readonly toolName?: string | undefined;
  /** Shell command text for `execute` permissions. */
  readonly command?: string | undefined;
  /** Workspace root the harness runs in; indexing is meaningless without it. */
  readonly cwd?: string | undefined;
  /** Resolved `codedb` binary; defaults to [`resolveCodedbBinary`]. */
  readonly codedbCommand?: string | undefined;
  /** Environment to read the bypass flag from; defaults to `process.env`. */
  readonly environment?:
    | Readonly<Record<string, string | undefined>>
    | undefined;
  /** Index probe override, so tests never spawn a real `codedb`. */
  readonly isIndexedFile?:
    | ((cwd: string, targetPath: string) => boolean)
    | undefined;
}

const ALLOW: CodedbGuardDecision = { allowAutoApprove: true };

/** Built-in search tools that duplicate `codedb context` / `explain`. */
const BLOCKED_SEARCH_TOOL_NAMES: ReadonlySet<string> = new Set([
  "codebase_search",
  "find_by_name",
  "grep",
  "grep_search",
  "ripgrep",
  "search_files",
]);

/** Single-file readers, never blocked: `codedb` has no `read this file` verb. */
const READ_TOOL_NAMES: ReadonlySet<string> = new Set([
  "read",
  "read_file",
  "view_file",
]);

const READ_TOOL_KINDS: ReadonlySet<string> = new Set(["read"]);

/** Shell verbs that search a tree and must go through `codedb` instead. */
const SEARCH_VERBS: ReadonlySet<string> = new Set([
  "ack",
  "ag",
  "egrep",
  "fgrep",
  "grep",
  "rg",
  "ripgrep",
]);

/** Shell verbs that dump whole files (`sed` joins them only without `-i`). */
const PEEK_VERBS: ReadonlySet<string> = new Set(["cat", "head", "tail"]);

/** Verbs whose first operand is a pattern or script, not a path. */
const SCANNER_VERBS: ReadonlySet<string> = new Set([...SEARCH_VERBS, "sed"]);

/** `sed` short-flag clusters that carry an in-place edit (`-i`, `-Ei`, `-i.bak`). */
const IN_PLACE_SED_FLAG = /^-[Ealnrsuz]*i/u;

const ENV_ASSIGNMENT = /^[A-Za-z_][A-Za-z0-9_]*=/u;

const PATH_LIKE_EXTENSION = /\.[A-Za-z0-9]+$/u;

const GLOB_CHARACTER = /[*?[]/u;

/** Index of the first glob metacharacter (`*`, `?`, or a `[` expression). */
const globIndexIn = (value: string): number => {
  const wildcard = value.search(GLOB_CHARACTER);
  const bracket = value.indexOf("[");
  if (wildcard === -1) {
    return bracket;
  }
  if (bracket === -1) {
    return wildcard;
  }
  return Math.min(wildcard, bracket);
};

/** Shell operators the tokenizer recognizes, longest match first. */
const SHELL_OPERATORS: readonly string[] = [
  "<<-",
  "<<<",
  "&>>",
  "&&",
  "||",
  ">>",
  ">|",
  "&>",
  "<>",
  "<<",
  "<",
  ">",
  "|",
  ";",
  "&",
];

const OUTPUT_REDIRECT_OPERATORS: ReadonlySet<string> = new Set([
  ">",
  ">>",
  ">|",
  "&>",
  "&>>",
]);

const INPUT_REDIRECT_OPERATORS: ReadonlySet<string> = new Set(["<", "<>"]);

const HEREDOC_OPERATORS: ReadonlySet<string> = new Set(["<<", "<<-"]);

/** Operators that end one command and start the next. */
const CHAIN_OPERATORS: ReadonlySet<string> = new Set([
  "&",
  "&&",
  ";",
  "|",
  "||",
]);

type ShellToken =
  | { readonly kind: "operator"; readonly value: string }
  | { readonly kind: "word"; readonly value: string };

interface ShellSegment {
  /** True when the previous chain link ended with `|`, so stdin is a pipe. */
  readonly pipedFromPrevious: boolean;
  readonly tokens: readonly ShellToken[];
}

interface ParsedSegment {
  /** Words after the verb, flags included. */
  readonly args: readonly string[];
  readonly hasOutputRedirect: boolean;
  /** `< file` / `<> file` targets: read, so they are checked like operands. */
  readonly inputPaths: readonly string[];
  readonly verb: string;
}

interface GuardContext {
  readonly cwd: string;
  readonly hasPipe: boolean;
  readonly isIndexed: (targetPath: string) => boolean;
}

const stripQuotes = (value: string): string => value.replaceAll(/['"`]/gu, "");

/** `sed -i`, `sed -Ei`, `sed -i.bak`, `sed --in-place=.orig`. */
const hasInPlaceSedFlag = (args: readonly string[]): boolean =>
  args.some(
    (arg) =>
      arg === "--in-place" ||
      arg.startsWith("--in-place=") ||
      IN_PLACE_SED_FLAG.test(arg)
  );

const isFlag = (word: string): boolean => word.startsWith("-");

const operatorAt = (text: string, index: number): string | null => {
  for (const operator of SHELL_OPERATORS) {
    if (text.startsWith(operator, index)) {
      return operator;
    }
  }
  return null;
};

/**
 * Splits a command line into words and operators, keeping quoted spans (and
 * their quotes) whole and turning a newline into a `;` chain separator. A
 * numeric prefix in front of a redirect (`2>`, `1>>`) is a file descriptor and
 * is dropped rather than reported as an operand.
 */
const tokenizeShell = (text: string): ShellToken[] => {
  const tokens: ShellToken[] = [];
  let word = "";
  let index = 0;
  const flush = (): void => {
    if (word.length > 0) {
      tokens.push({ kind: "word", value: word });
      word = "";
    }
  };
  while (index < text.length) {
    const char = text[index] ?? "";
    if (char === "'" || char === '"') {
      const close = text.indexOf(char, index + 1);
      const end = close === -1 ? text.length : close + 1;
      word += text.slice(index, end);
      index = end;
      continue;
    }
    if (char === "\\" && index + 1 < text.length) {
      word += text.slice(index, index + 2);
      index += 2;
      continue;
    }
    if (char === "\n") {
      flush();
      tokens.push({ kind: "operator", value: ";" });
      index += 1;
      continue;
    }
    if (char === " " || char === "\t") {
      flush();
      index += 1;
      continue;
    }
    const operator = operatorAt(text, index);
    if (operator !== null) {
      if (/^\d+$/u.test(word)) {
        word = "";
      }
      flush();
      tokens.push({ kind: "operator", value: operator });
      index += operator.length;
      continue;
    }
    word += char;
    index += 1;
  }
  flush();
  return tokens;
};

/** The heredoc delimiter a line opens (`<<'EOF'`, `<<-EOF`), if any. */
const heredocDelimiterOf = (line: string): string | null => {
  const tokens = tokenizeShell(line);
  for (let index = 0; index < tokens.length; index += 1) {
    const token = tokens[index];
    if (token?.kind !== "operator" || !HEREDOC_OPERATORS.has(token.value)) {
      continue;
    }
    const next = tokens[index + 1];
    return next?.kind === "word" ? stripQuotes(next.value) : null;
  }
  return null;
};

/**
 * Drops heredoc bodies (and their terminator lines) so `cat > f <<'EOF'` body
 * lines are never parsed as commands of their own.
 */
const stripHeredocBodies = (command: string): string => {
  const kept: string[] = [];
  let delimiter: string | null = null;
  for (const line of command.split("\n")) {
    if (delimiter === null) {
      kept.push(line);
      delimiter = heredocDelimiterOf(line);
      continue;
    }
    if (line.trim() === delimiter) {
      delimiter = null;
    }
  }
  return kept.join("\n");
};

const splitShellSegments = (command: string): ShellSegment[] => {
  const tokens = tokenizeShell(stripHeredocBodies(command));
  const segments: ShellSegment[] = [];
  let current: ShellToken[] = [];
  let separator: string | null = null;
  const flush = (): void => {
    if (current.length > 0) {
      segments.push({ pipedFromPrevious: separator === "|", tokens: current });
    }
    current = [];
  };
  for (const token of tokens) {
    if (token.kind === "operator" && CHAIN_OPERATORS.has(token.value)) {
      flush();
      separator = token.value;
      continue;
    }
    current.push(token);
  }
  flush();
  return segments;
};

const parseSegment = (tokens: readonly ShellToken[]): ParsedSegment | null => {
  const words: string[] = [];
  const inputPaths: string[] = [];
  let hasOutputRedirect = false;
  let pendingOutput = false;
  let pendingInput = false;
  let pendingHeredoc = false;
  for (const token of tokens) {
    if (token.kind === "operator") {
      if (OUTPUT_REDIRECT_OPERATORS.has(token.value)) {
        hasOutputRedirect = true;
        pendingOutput = true;
        continue;
      }
      if (HEREDOC_OPERATORS.has(token.value)) {
        pendingHeredoc = true;
        continue;
      }
      if (INPUT_REDIRECT_OPERATORS.has(token.value)) {
        pendingInput = true;
      }
      continue;
    }
    if (pendingHeredoc) {
      pendingHeredoc = false;
      continue;
    }
    if (pendingOutput) {
      pendingOutput = false;
      continue;
    }
    if (pendingInput) {
      pendingInput = false;
      inputPaths.push(stripQuotes(token.value));
      continue;
    }
    words.push(token.value);
  }
  let start = 0;
  while (start < words.length && ENV_ASSIGNMENT.test(words[start] ?? "")) {
    start += 1;
  }
  const verbWord = words[start];
  if (verbWord === undefined) {
    return null;
  }
  const verb = path.basename(stripQuotes(verbWord)).toLowerCase();
  if (verb.length === 0) {
    return null;
  }
  return {
    args: words.slice(start + 1),
    hasOutputRedirect,
    inputPaths,
    verb,
  };
};

const looksLikePath = (word: string, cwd: string): boolean => {
  const value = stripQuotes(word).trim();
  if (value.length === 0 || value === "-") {
    return false;
  }
  if (value === "." || value === "..") {
    return true;
  }
  if (
    value.startsWith("/") ||
    value.startsWith("./") ||
    value.startsWith("../") ||
    value.startsWith("~/")
  ) {
    return true;
  }
  if (value.includes("/")) {
    return true;
  }
  if (PATH_LIKE_EXTENSION.test(value)) {
    return true;
  }
  try {
    return fs.existsSync(path.resolve(cwd, value));
  } catch {
    return false;
  }
};

/** Resolves `word` against `cwd`, keeping only the concrete part of a glob. */
const resolveTargetPath = (cwd: string, word: string): string | null => {
  const value = stripQuotes(word).trim();
  if (value.length === 0) {
    return null;
  }
  const globIndex = globIndexIn(value);
  if (globIndex === -1) {
    return path.resolve(cwd, value);
  }
  const concrete = value.slice(0, globIndex);
  if (concrete.length === 0) {
    return path.resolve(cwd);
  }
  const directory = concrete.endsWith("/") ? concrete : path.dirname(concrete);
  return path.resolve(cwd, directory.length === 0 ? "." : directory);
};

const operandsOf = (parsed: ParsedSegment): readonly string[] => [
  ...parsed.args.filter((arg) => !isFlag(arg)),
  ...parsed.inputPaths,
];

/** `cat > file`, `cat >> file`, `cat <<'EOF' > file`: a write, not a read. */
const isWriteOnlyCat = (
  parsed: ParsedSegment,
  operands: readonly string[]
): boolean =>
  parsed.verb === "cat" && parsed.hasOutputRedirect && operands.length === 0;

/**
 * `cat <file>` with no pipe, no flag, and one file at or below
 * [`CODEDB_GUARD_SMALL_READ_BYTES`]: the same bytes `read_file` would return.
 */
const isSmallWholeFileRead = (
  parsed: ParsedSegment,
  segment: ShellSegment,
  context: GuardContext,
  targets: readonly string[]
): boolean => {
  if (context.hasPipe || segment.pipedFromPrevious) {
    return false;
  }
  if (
    parsed.verb !== "cat" ||
    parsed.args.some(isFlag) ||
    targets.length !== 1
  ) {
    return false;
  }
  const resolved = resolveTargetPath(context.cwd, targets[0] ?? "");
  if (resolved === null) {
    return false;
  }
  try {
    const stat = fs.statSync(resolved);
    return stat.isFile() && stat.size <= CODEDB_GUARD_SMALL_READ_BYTES;
  } catch {
    return false;
  }
};

/**
 * Indexed targets one chain segment would read: a search verb over an indexed
 * tree, a peek verb over an indexed file. Exempt shapes return nothing.
 */
const indexedTargetsOfSegment = (
  segment: ShellSegment,
  context: GuardContext
): readonly string[] => {
  const parsed = parseSegment(segment.tokens);
  if (parsed === null) {
    return [];
  }
  const isScanner = SEARCH_VERBS.has(parsed.verb);
  if (!(isScanner || PEEK_VERBS.has(parsed.verb) || parsed.verb === "sed")) {
    return [];
  }
  const operands = operandsOf(parsed);
  if (parsed.verb === "sed" && hasInPlaceSedFlag(parsed.args)) {
    return [];
  }
  if (isWriteOnlyCat(parsed, operands)) {
    return [];
  }
  const candidates = SCANNER_VERBS.has(parsed.verb)
    ? operands.slice(1)
    : operands;
  const targets = candidates.filter((candidate) =>
    looksLikePath(candidate, context.cwd)
  );
  if (targets.length === 0) {
    if (segment.pipedFromPrevious || !isScanner) {
      return [];
    }
    return context.isIndexed(context.cwd) ? [context.cwd] : [];
  }
  if (isSmallWholeFileRead(parsed, segment, context, targets)) {
    return [];
  }
  const indexed: string[] = [];
  for (const target of targets) {
    const resolved = resolveTargetPath(context.cwd, target);
    if (resolved !== null && context.isIndexed(resolved)) {
      indexed.push(resolved);
    }
  }
  return indexed;
};

const canonicalDirectory = (cwd: string): string => {
  try {
    return fs.realpathSync(cwd);
  } catch {
    return path.resolve(cwd);
  }
};

const outlineCache = new Map<string, boolean>();

/** Drops memoized `codedb outline` probes (tests, workspace re-index). */
export const clearCodedbGuardCache = (): void => {
  outlineCache.clear();
};

const probeIndexed = (input: {
  command: string;
  cwd: string;
  targetPath: string;
}): boolean => {
  let stat: fs.Stats;
  try {
    stat = fs.statSync(input.targetPath);
  } catch {
    return false;
  }
  if (stat.isDirectory()) {
    // `outline` describes a file; a directory counts as indexed when the tree
    // holds code files, so a search over `src/` does not slip past the guard.
    return countWorkspaceCodeFiles(input.targetPath, MIN_REPO_CODE_FILES) > 0;
  }
  const relative = path.relative(input.cwd, input.targetPath);
  const listed =
    relative.length > 0 &&
    !relative.startsWith("..") &&
    !path.isAbsolute(relative)
      ? relative
      : input.targetPath;
  const result = spawnSync(input.command, ["outline", listed], {
    cwd: input.cwd,
    encoding: "utf-8",
    stdio: ["ignore", "pipe", "ignore"],
    timeout: CODEDB_OUTLINE_TIMEOUT_MS,
  });
  return result.status === 0 && (result.stdout ?? "").trim().length > 0;
};

const isIndexedByCodedb = (input: {
  command: string;
  cwd: string;
  targetPath: string;
}): boolean => {
  const key = `${input.cwd}\0${input.targetPath}`;
  const cached = outlineCache.get(key);
  if (cached !== undefined) {
    return cached;
  }
  const indexed = probeIndexed(input);
  if (outlineCache.size >= MAX_OUTLINE_CACHE_ENTRIES) {
    outlineCache.clear();
  }
  outlineCache.set(key, indexed);
  return indexed;
};

const indexProbe = (
  input: CodedbGuardInput,
  cwd: string
): ((targetPath: string) => boolean) => {
  const injected = input.isIndexedFile;
  if (injected !== undefined) {
    return (targetPath) => injected(cwd, targetPath);
  }
  const command = input.codedbCommand ?? resolveCodedbBinary()?.path;
  if (command === undefined || command.length === 0) {
    return () => false;
  }
  return (targetPath) => isIndexedByCodedb({ command, cwd, targetPath });
};

/** Whether the shell tool this permission frame describes runs a command. */
export const isShellExecuteTool = (kind: string, toolName: string): boolean =>
  kind === "execute" || toolName === "bash" || toolName === "terminal";

const searchToolWarning = (label: string): string =>
  `CodeDB guard: built-in \`${label}\` search is disabled because this workspace is indexed by codedb. Use codedb MCP instead — context (task orientation), explain/around (definition + call sites), callpath (execution trace), list_dir (tree), outline (file structure). Set SAKTI_NO_CODEDB_GUARD=1 to bypass.`;

/**
 * Decides whether a `session/request_permission` frame duplicates `codedb`.
 * Returns `{ allowAutoApprove: true }` for everything the guard does not own,
 * so a caller can fall through to its own phase policy.
 */
export const evaluateCodedbGuard = (
  input: CodedbGuardInput
): CodedbGuardDecision => {
  const environment = input.environment ?? process.env;
  if (!input.codedbActive || environment[CODEDB_GUARD_DISABLE_ENV] === "1") {
    return ALLOW;
  }
  const kind = (input.kind ?? "").trim().toLowerCase();
  const toolName = (input.toolName ?? "").trim().toLowerCase();
  if (READ_TOOL_KINDS.has(kind) || READ_TOOL_NAMES.has(toolName)) {
    return ALLOW;
  }
  if (kind === "search" || BLOCKED_SEARCH_TOOL_NAMES.has(toolName)) {
    const label = toolName.length > 0 ? toolName : kind;
    return {
      allowAutoApprove: false,
      reject: true,
      warning: searchToolWarning(label),
    };
  }
  const command = input.command?.trim() ?? "";
  const { cwd } = input;
  if (
    cwd === undefined ||
    cwd.length === 0 ||
    !isShellExecuteTool(kind, toolName)
  ) {
    return ALLOW;
  }
  if (command.length === 0) {
    return ALLOW;
  }
  const context: GuardContext = {
    cwd: canonicalDirectory(cwd),
    hasPipe: command.includes("|"),
    isIndexed: indexProbe(input, cwd),
  };
  for (const segment of splitShellSegments(command)) {
    if (indexedTargetsOfSegment(segment, context).length > 0) {
      return {
        allowAutoApprove: false,
        reject: true,
        warning: CODEDB_SHELL_GUARD_WARNING,
      };
    }
  }
  return ALLOW;
};
