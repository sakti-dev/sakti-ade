import type { ToolCallPart } from "./shared";

export type ToolCategory =
  | "read"
  | "search"
  | "listFiles"
  | "command"
  | "fileChange"
  | "webSearch"
  | "mcpToolCall"
  | "subAgentActivity"
  | "todoList"
  | "think"
  | "other";

export type ToolIconName =
  | "eye"
  | "search"
  | "folder"
  | "square-terminal"
  | "pencil"
  | "globe"
  | "plug"
  | "bot"
  | "list-checks"
  | "brain"
  | "wrench";

export interface DiffLineView {
  kind: "add" | "del" | "ctx";
  lineNumber?: number;
  text: string;
}

export interface DiffStatsView {
  additions: number;
  deletions: number;
}

export interface ReadLineView {
  lineNumber: number;
  text: string;
}

export interface SearchGroupView {
  file: string;
  matches: { line?: string; text: string }[];
}

export interface McpToolInfo {
  server: string;
  tool: string;
  args: { key: string; value: string }[];
}

export interface ToolLineView {
  category: ToolCategory;
  iconName: ToolIconName;
  verb: string | null;
  target: string;
  titleAttr: string;
  filePath: string | null;
  fullCommand: string | null;
  detailInput: string | null;
  output: string | null;
  exitCode: number | undefined;
  failed: boolean;
  status: "running" | "completed" | "error";
  hasDetail: boolean;
  diffStats: DiffStatsView | null;
  diffLines: DiffLineView[] | null;
  readLines: ReadLineView[] | null;
  searchGroups: SearchGroupView[] | null;
  mcpInfo: McpToolInfo | null;
}

const MAX_PREVIEW_LENGTH = 84;
const MAX_OUTPUT_DETAIL_LENGTH = 4000;

const ICON_BY_CATEGORY: Record<ToolCategory, ToolIconName> = {
  command: "square-terminal",
  fileChange: "pencil",
  listFiles: "folder",
  mcpToolCall: "plug",
  other: "wrench",
  read: "eye",
  search: "search",
  subAgentActivity: "bot",
  think: "brain",
  todoList: "list-checks",
  webSearch: "globe",
};

const COMMAND_NAMES = new Set([
  "bash",
  "command",
  "exec",
  "exec_command",
  "execute",
  "local_shell",
  "powershell",
  "run_command",
  "run_commands",
  "run_shell_command",
  "run_terminal_cmd",
  "run_terminal_command",
  "shell",
  "shell_command",
  "terminal",
]);

const READ_NAMES = new Set([
  "cat",
  "file_read",
  "open_file",
  "read",
  "read_file",
  "view_code_item",
  "view_file",
  "view_file_outline",
]);

const SEARCH_NAMES = new Set([
  "codebase_search",
  "find_by_name",
  "glob",
  "grep",
  "grep_search",
  "ripgrep",
  "search",
  "search_files",
]);

const LIST_NAMES = new Set(["find", "find_files", "list", "list_dir", "ls"]);

const FILE_CHANGE_NAMES = new Set([
  "apply_patch",
  "delete",
  "delete_file",
  "diff",
  "edit",
  "move",
  "multi_replace_file_content",
  "patch",
  "rename",
  "replace_file_content",
  "search_replace",
  "write",
  "write_file",
  "write_to_file",
]);

const WEB_NAMES = new Set([
  "fetch",
  "search_web",
  "web_fetch",
  "web_search",
  "webfetch",
  "websearch",
]);

const SUBAGENT_NAMES = new Set([
  "agent",
  "invoke_subagent",
  "subagent",
  "task",
]);
const TODO_NAMES = new Set(["todo", "todo_list", "todowrite", "update_plan"]);

const EXPLORE_CATEGORIES = new Set<ToolCategory>([
  "read",
  "search",
  "listFiles",
]);

const LOGIN_SHELL_RE =
  /^(?:\/(?:usr\/)?bin\/)?(?:ba|z|da)?sh\s+-[a-z]*c\s+(['"])([\s\S]*)\1$/;

function unwrapShellCommand(raw: string): string {
  const trimmed = raw.trim();
  const match = LOGIN_SHELL_RE.exec(trimmed);
  return match?.[2] ? match[2].trim() : trimmed;
}

function truncatePreview(text: string): string {
  const collapsed = text.replace(/\s+/g, " ").trim();
  if (collapsed.length <= MAX_PREVIEW_LENGTH) {
    return collapsed;
  }
  return `${collapsed.slice(0, MAX_PREVIEW_LENGTH - 1)}…`;
}

function normalizeInput(input: unknown): unknown {
  if (typeof input !== "string") {
    return input;
  }
  const trimmed = input.trimStart();
  if (!trimmed.startsWith("{") && !trimmed.startsWith("[")) {
    return input;
  }
  try {
    const parsed: unknown = JSON.parse(input);
    return parsed !== null && typeof parsed === "object" ? parsed : input;
  } catch {
    return input;
  }
}

function asRecord(value: unknown): Record<string, unknown> | null {
  return value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}

function readDetails(part: ToolCallPart): {
  acpKind?: string;
  exitCode?: number;
  kind?: string;
  locations?: readonly { path?: string; line?: number }[];
  title?: string;
} {
  return asRecord(part.details) ?? {};
}

function firstString(
  obj: Record<string, unknown>,
  keys: readonly string[]
): string | null {
  for (const key of keys) {
    const val = obj[key];
    if (typeof val === "string" && val.trim().length > 0) {
      return val.trim();
    }
    if (
      Array.isArray(val) &&
      val.length > 0 &&
      val.every((x) => typeof x === "string")
    ) {
      return val.join(" ");
    }
  }
  return null;
}

function extractFilePath(
  obj: Record<string, unknown> | null,
  details: ReturnType<typeof readDetails>
): string | null {
  if (obj) {
    const fromArgs = firstString(obj, [
      "file_path",
      "filePath",
      "TargetFile",
      "AbsolutePath",
      "path",
      "notebook_path",
      "dirPath",
    ]);
    if (fromArgs) {
      return fromArgs;
    }
    if (Array.isArray(obj.files) && obj.files.length > 0) {
      const first = asRecord(obj.files[0]);
      if (first) {
        const nested = firstString(first, ["filePath", "file_path", "path"]);
        if (nested) return nested;
      }
    }
  }
  const locPath = details.locations?.[0]?.path;
  return typeof locPath === "string" && locPath.trim().length > 0
    ? locPath.trim()
    : null;
}

function stripTitlePrefix(title: string): { prefix: string; body: string } {
  const idx = title.indexOf(":");
  if (idx > 0) {
    const left = title.slice(0, idx).trim();
    if (left.length > 0 && !left.includes(" ")) {
      return { body: title.slice(idx + 1).trim(), prefix: left.toLowerCase() };
    }
  }
  return { body: title.trim(), prefix: "" };
}

const HIDDEN_LIFECYCLE_TOOLS = new Set([
  "create_mission",
  "mcp__sakti__create_mission",
  "mcp__sakti__transition_mission",
  "mcp_sakti.create_mission",
  "mcp_sakti.transition_mission",
  "transition_mission",
]);

const EXPLORE_SUBAGENT_TOOLS = new Set([
  "explore",
  "mcp__sakti__explore",
  "mcp_sakti.explore",
]);

export function isExploreSubagentTool(toolName: string): boolean {
  return EXPLORE_SUBAGENT_TOOLS.has(toolName.trim().toLowerCase());
}

/**
 * Sakti gate tools (`create_mission`, `transition_mission`) are already
 * represented by `MissionActions` while pending and `NoticePart` once settled.
 */
export function isHiddenLifecycleTool(toolName: string): boolean {
  return HIDDEN_LIFECYCLE_TOOLS.has(toolName.trim().toLowerCase());
}

function normalizeCodedbToolName(word: string): string | null {
  if (word.startsWith("mcp__codedb__")) {
    return word.slice("mcp__codedb__".length);
  }
  if (word.startsWith("mcp_codedb.")) {
    return word.slice("mcp_codedb.".length);
  }
  if (word.startsWith("codedb_")) {
    return word;
  }
  return null;
}

function parseMcpServerAndTool(rawName: string): {
  server: string;
  tool: string;
} {
  const lower = rawName.trim();
  if (lower.toLowerCase().startsWith("mcp__")) {
    const parts = lower.slice(5).split("__").filter(Boolean);
    if (parts.length >= 2) {
      return {
        server: parts[0]!.replaceAll(/[_-]+/g, " "),
        tool: parts.slice(1).join(" ").replaceAll(/[_-]+/g, " "),
      };
    }
    return {
      server: "mcp",
      tool: lower.slice(5).replaceAll(/[_-]+/g, " "),
    };
  }
  if (lower.toLowerCase().startsWith("mcp_")) {
    const rest = lower.slice(4);
    const dot = rest.indexOf(".");
    if (dot > 0) {
      return {
        server: rest.slice(0, dot).replaceAll(/[_-]+/g, " "),
        tool: rest
          .slice(dot + 1)
          .replaceAll(/[_-]+/g, " "),
      };
    }
  }
  return { server: "mcp", tool: humanizeToolName(rawName) };
}

function formatMcpLabel(rawName: string): string {
  const { server, tool } = parseMcpServerAndTool(rawName);
  return `${server}: ${tool}`;
}

function humanizeToolName(rawName: string): string {
  return rawName.replaceAll(/[_-]+/g, " ").replaceAll(/\s+/g, " ").trim();
}

export function classifyToolCategory(
  toolName: string,
  acpKind?: string,
  detailsKind?: string
): ToolCategory {
  const word = toolName.trim().toLowerCase();
  if (isExploreSubagentTool(word)) {
    return "subAgentActivity";
  }
  const codedbTool = normalizeCodedbToolName(word);
  if (codedbTool !== null) {
    return codedbTool === "codedb_list_dir" || codedbTool === "codedb_ls"
      ? "listFiles"
      : "search";
  }
  if (word.startsWith("mcp__") || word.startsWith("mcp_")) {
    return "mcpToolCall";
  }
  if (COMMAND_NAMES.has(word)) return "command";
  if (
    LIST_NAMES.has(word) ||
    (READ_NAMES.has(word) && detailsKind === "directory")
  ) {
    return "listFiles";
  }
  if (READ_NAMES.has(word)) return "read";
  if (SEARCH_NAMES.has(word)) return "search";
  if (FILE_CHANGE_NAMES.has(word)) return "fileChange";
  if (WEB_NAMES.has(word)) return "webSearch";
  if (SUBAGENT_NAMES.has(word)) return "subAgentActivity";
  if (TODO_NAMES.has(word)) return "todoList";
  if (word === "think") return "think";

  switch (acpKind) {
    case "execute":
    case "command":
      return "command";
    case "read":
      return "read";
    case "search":
      return "search";
    case "edit":
    case "delete":
    case "move":
      return "fileChange";
    case "fetch":
      return "webSearch";
    case "think":
      return "think";
    default:
      return "other";
  }
}

export function isExploreToolCategory(part: ToolCallPart): boolean {
  const details = readDetails(part);
  const category = classifyToolCategory(
    part.toolName,
    details.acpKind,
    details.kind
  );
  return EXPLORE_CATEGORIES.has(category);
}

function phaseVerb(
  status: "running" | "completed" | "error",
  verbs: { running: string; completed: string; failed: string }
): string {
  if (status === "running") return verbs.running;
  if (status === "error") return verbs.failed;
  return verbs.completed;
}

function resolveCategoryVerbAndTarget(
  category: ToolCategory,
  toolName: string,
  status: "running" | "completed" | "error",
  obj: Record<string, unknown> | null,
  details: ReturnType<typeof readDetails>,
  rawInput: unknown
): {
  verb: string | null;
  target: string;
  titleAttr: string;
  filePath: string | null;
  fullCommand: string | null;
} {
  const rawTitle =
    (obj && firstString(obj, ["title"])) ??
    (typeof details.title === "string" ? details.title : "") ??
    "";
  const parsedTitle = stripTitlePrefix(rawTitle);
  const filePath = extractFilePath(obj, details);
  const commandRaw =
    (obj && firstString(obj, ["command", "cmd", "CommandLine"])) ??
    (category === "command" && parsedTitle.body ? parsedTitle.body : null) ??
    (typeof rawInput === "string" && category === "command" ? rawInput : null);
  const fullCommand = commandRaw ? unwrapShellCommand(commandRaw) : null;

  const fallbackTarget =
    (obj &&
      firstString(obj, [
        "query",
        "pattern",
        "directory",
        "url",
        "description",
        "prompt",
      ])) ??
    parsedTitle.body;

  if (category === "command") {
    const target = fullCommand
      ? truncatePreview(fullCommand)
      : truncatePreview(fallbackTarget);
    return {
      filePath: null,
      fullCommand: fullCommand && fullCommand !== target ? fullCommand : null,
      target,
      titleAttr: fullCommand ?? target,
      verb: status === "running" ? "Running" : "Ran",
    };
  }

  if (category === "read" || category === "fileChange") {
    const isRead = category === "read";
    const verb = phaseVerb(
      status,
      isRead
        ? { completed: "Read", failed: "Tried to read", running: "Reading" }
        : { completed: "Edited", failed: "Tried to edit", running: "Editing" }
    );
    const basename = filePath
      ?.split(/[\\/]/)
      .filter((s) => s.length > 0)
      .at(-1);
    const target = basename ?? truncatePreview(fallbackTarget);
    return {
      filePath,
      fullCommand: null,
      target,
      titleAttr: filePath ?? target,
      verb,
    };
  }

  if (category === "search") {
    const codedbTool = normalizeCodedbToolName(toolName.trim().toLowerCase());
    if (codedbTool !== null) {
      if (codedbTool === "codedb_explain") {
        const name = (obj && firstString(obj, ["name"])) ?? fallbackTarget;
        return {
          filePath: null,
          fullCommand: null,
          target: truncatePreview(name),
          titleAttr: name,
          verb: phaseVerb(status, {
            completed: "Explained",
            failed: "Tried to explain",
            running: "Explaining",
          }),
        };
      }
      if (codedbTool === "codedb_callpath") {
        const from = obj ? firstString(obj, ["from"]) : undefined;
        const to = obj ? firstString(obj, ["to"]) : undefined;
        const label =
          from && to ? `${from} → ${to}` : fallbackTarget || "callpath";
        return {
          filePath: null,
          fullCommand: null,
          target: truncatePreview(label),
          titleAttr: label,
          verb: phaseVerb(status, {
            completed: "Traced",
            failed: "Tried to trace",
            running: "Tracing",
          }),
        };
      }
      if (codedbTool === "codedb_context") {
        const task = (obj && firstString(obj, ["task"])) ?? fallbackTarget;
        return {
          filePath: null,
          fullCommand: null,
          target: truncatePreview(task),
          titleAttr: task,
          verb: phaseVerb(status, {
            completed: "Searched context",
            failed: "Tried to search context",
            running: "Searching context",
          }),
        };
      }
      if (codedbTool === "codedb_status") {
        return {
          filePath: null,
          fullCommand: null,
          target: "CodeDB index",
          titleAttr: "CodeDB index",
          verb: phaseVerb(status, {
            completed: "Checked",
            failed: "Failed checking",
            running: "Checking",
          }),
        };
      }
    }
    const target = truncatePreview(fallbackTarget || (filePath ?? ""));
    return {
      filePath: null,
      fullCommand: null,
      target,
      titleAttr: fallbackTarget || target,
      verb: phaseVerb(status, {
        completed: "Searched",
        failed: "Tried to search",
        running: "Searching",
      }),
    };
  }

  if (category === "listFiles") {
    const target = truncatePreview(fallbackTarget || (filePath ?? ""));
    return {
      filePath: null,
      fullCommand: null,
      target,
      titleAttr: filePath ?? target,
      verb: phaseVerb(status, {
        completed: "Listed",
        failed: "Tried to list",
        running: "Listing",
      }),
    };
  }

  if (category === "webSearch") {
    const lower = toolName.trim().toLowerCase();
    const isFetch =
      lower === "webfetch" || lower === "web_fetch" || lower === "fetch";
    if (isFetch) {
      const url = (obj && firstString(obj, ["url"])) ?? fallbackTarget;
      const target = truncatePreview(
        url.replace(/^[a-z][a-z\d+.-]*:\/\//i, "")
      );
      return {
        filePath: null,
        fullCommand: null,
        target,
        titleAttr: url,
        verb: phaseVerb(status, {
          completed: "Fetched",
          failed: "Tried to fetch",
          running: "Fetching",
        }),
      };
    }
    return {
      filePath: null,
      fullCommand: null,
      target: truncatePreview(fallbackTarget),
      titleAttr: fallbackTarget,
      verb: phaseVerb(status, {
        completed: "Searched the web",
        failed: "Tried to search the web",
        running: "Searching the web",
      }),
    };
  }

  if (category === "subAgentActivity") {
    return {
      filePath: null,
      fullCommand: null,
      target: truncatePreview(fallbackTarget),
      titleAttr: fallbackTarget,
      verb: "Subagent",
    };
  }

  if (category === "todoList") {
    return {
      filePath: null,
      fullCommand: null,
      target: truncatePreview(fallbackTarget),
      titleAttr: fallbackTarget,
      verb: status === "running" ? "Updating plan" : "Updated plan",
    };
  }

  if (category === "mcpToolCall") {
    return {
      filePath: null,
      fullCommand: null,
      target: truncatePreview(fallbackTarget),
      titleAttr: fallbackTarget,
      verb: formatMcpLabel(toolName),
    };
  }

  // Genuine custom / unknown tool: display its name + argument/title, never "Used other".
  const lower = toolName.trim().toLowerCase();
  const displayName =
    lower && lower !== "other" && lower !== "unknown"
      ? humanizeToolName(toolName)
      : null;
  if (!displayName && !fallbackTarget) {
    return {
      filePath: null,
      fullCommand: null,
      target: status === "running" ? "Running tool" : "Tool call",
      titleAttr: "Tool call",
      verb: null,
    };
  }
  return {
    filePath: null,
    fullCommand: null,
    target: truncatePreview(fallbackTarget),
    titleAttr: fallbackTarget || displayName || "",
    verb: displayName,
  };
}

export function truncateOutputDetail(text: string): string {
  if (text.length <= MAX_OUTPUT_DETAIL_LENGTH) {
    return text;
  }
  return `${text.slice(0, MAX_OUTPUT_DETAIL_LENGTH - 1)}…`;
}

function buildFileChangeDiff(
  obj: Record<string, unknown> | null,
  output: string | null
): { diffLines: DiffLineView[] | null; diffStats: DiffStatsView | null } {
  if (obj !== null) {
    const oldText = firstString(obj, [
      "old_string",
      "oldString",
      "TargetContent",
      "oldContent",
    ]);
    const newText = firstString(obj, [
      "new_string",
      "newString",
      "ReplacementContent",
      "newContent",
    ]);
    if (oldText !== null && newText !== null) {
      const lines: DiffLineView[] = [];
      const oldLines = oldText.split("\n");
      const newLines = newText.split("\n");
      for (const line of oldLines) {
        lines.push({ kind: "del", text: line });
      }
      for (const line of newLines) {
        lines.push({ kind: "add", text: line });
      }
      return {
        diffLines: lines.slice(0, 80),
        diffStats: {
          additions: newLines.length,
          deletions: oldLines.length,
        },
      };
    }
    const writeContent = firstString(obj, [
      "CodeContent",
      "content",
      "text",
      "new_content",
    ]);
    if (writeContent !== null) {
      const added = writeContent.split("\n");
      return {
        diffLines: added.slice(0, 80).map((text, idx) => ({
          kind: "add" as const,
          lineNumber: idx + 1,
          text,
        })),
        diffStats: {
          additions: added.length,
          deletions: 0,
        },
      };
    }
  }
  if (output !== null) {
    const rawLines = output.split("\n");
    const parsed: DiffLineView[] = [];
    let additions = 0;
    let deletions = 0;
    for (const line of rawLines) {
      if (line.startsWith("+++") || line.startsWith("---")) {
        continue;
      }
      if (line.startsWith("+")) {
        additions += 1;
        parsed.push({ kind: "add", text: line.slice(1) });
      } else if (line.startsWith("-")) {
        deletions += 1;
        parsed.push({ kind: "del", text: line.slice(1) });
      } else if (line.startsWith(" ")) {
        parsed.push({ kind: "ctx", text: line.slice(1) });
      }
    }
    if (additions > 0 || deletions > 0) {
      return {
        diffLines: parsed.slice(0, 80),
        diffStats: { additions, deletions },
      };
    }
  }
  return { diffLines: null, diffStats: null };
}

function buildReadLines(
  obj: Record<string, unknown> | null,
  output: string | null
): ReadLineView[] | null {
  if (output === null) {
    return null;
  }
  const rawLines = output.split("\n");
  if (rawLines.length === 0) {
    return null;
  }
  const startLine =
    obj !== null && typeof obj.StartLine === "number"
      ? obj.StartLine
      : obj !== null && typeof obj.offset === "number"
        ? obj.offset
        : 1;
  const numberedLineRe = /^\s*(\d+)(?::|\t|\s*\|\s?)(.*)$/;
  return rawLines.slice(0, 80).map((line, index) => {
    const match = numberedLineRe.exec(line);
    if (match) {
      return {
        lineNumber: Number.parseInt(match[1]!, 10),
        text: match[2] ?? "",
      };
    }
    return {
      lineNumber: startLine + index,
      text: line,
    };
  });
}

function buildSearchGroups(output: string | null): SearchGroupView[] | null {
  if (output === null) {
    return null;
  }
  const groups = new Map<string, { line?: string; text: string }[]>();
  const lineRe = /^([^\s:][^:]*):(\d+):(.*)$/;
  for (const rawLine of output.split("\n")) {
    const match = lineRe.exec(rawLine.trim());
    if (!match) {
      continue;
    }
    const file = match[1]!;
    const line = match[2]!;
    const text = match[3]!.trim();
    const list = groups.get(file) ?? [];
    list.push({ line, text });
    groups.set(file, list);
  }
  if (groups.size === 0) {
    return null;
  }
  return Array.from(groups.entries())
    .slice(0, 12)
    .map(([file, matches]) => ({ file, matches: matches.slice(0, 6) }));
}

function buildMcpInfo(
  rawName: string,
  obj: Record<string, unknown> | null
): McpToolInfo {
  const { server, tool } = parseMcpServerAndTool(rawName);
  const args: { key: string; value: string }[] = [];
  if (obj !== null) {
    for (const [key, val] of Object.entries(obj)) {
      if (key === "title" || val === undefined || val === null) {
        continue;
      }
      const formatted =
        typeof val === "string"
          ? val
          : typeof val === "number" || typeof val === "boolean"
            ? String(val)
            : JSON.stringify(val);
      args.push({ key, value: formatted });
    }
  }
  return { args: args.slice(0, 8), server, tool };
}

export function buildToolLineView(part: ToolCallPart): ToolLineView {
  const status: "running" | "completed" | "error" =
    part.status === "running"
      ? "running"
      : part.status === "error"
        ? "error"
        : "completed";
  const normalizedInput = normalizeInput(part.input);
  const obj = asRecord(normalizedInput);
  const details = readDetails(part);

  const rawTitle =
    (obj && firstString(obj, ["title"])) ??
    (typeof details.title === "string" ? details.title : "") ??
    "";
  const parsedTitle = stripTitlePrefix(rawTitle);
  const effectiveName =
    part.toolName &&
    part.toolName.trim().toLowerCase() !== "other" &&
    part.toolName.trim().toLowerCase() !== "unknown"
      ? part.toolName
      : parsedTitle.prefix || part.toolName;

  const category = classifyToolCategory(
    effectiveName,
    details.acpKind,
    details.kind
  );
  const iconName = ICON_BY_CATEGORY[category];
  const resolved = resolveCategoryVerbAndTarget(
    category,
    effectiveName,
    status,
    obj,
    details,
    normalizedInput
  );

  const output =
    typeof part.result === "string" &&
    part.result.trim().length > 0 &&
    part.result !== rawTitle
      ? part.result
      : null;

  const PRIMARY_DISPLAY_KEYS = new Set([
    "CommandLine",
    "cmd",
    "command",
    "directory",
    "filePath",
    "file_path",
    "path",
    "pattern",
    "query",
    "title",
    "url",
  ]);
  let detailInput: string | null = null;
  if (obj && !resolved.fullCommand && !output) {
    const extraKeys = Object.keys(obj).filter(
      (k) => !PRIMARY_DISPLAY_KEYS.has(k)
    );
    if (extraKeys.length > 0) {
      try {
        const pretty = JSON.stringify(obj, null, 2);
        if (pretty && pretty !== "{}") {
          detailInput = pretty;
        }
      } catch {
        detailInput = null;
      }
    }
  }

  const exitCode =
    typeof details.exitCode === "number" ? details.exitCode : undefined;
  const failed =
    status === "error" || (exitCode !== undefined && exitCode !== 0);

  const fileDiff =
    category === "fileChange"
      ? buildFileChangeDiff(obj, output)
      : { diffLines: null, diffStats: null };
  const readLines =
    category === "read" ? buildReadLines(obj, output) : null;
  const searchGroups =
    category === "search" ? buildSearchGroups(output) : null;
  const mcpInfo =
    category === "mcpToolCall" ? buildMcpInfo(effectiveName, obj) : null;

  const hasDetail = Boolean(
    output ||
      resolved.fullCommand ||
      detailInput ||
      fileDiff.diffLines ||
      (mcpInfo !== null && mcpInfo.args.length > 0)
  );

  return {
    category,
    detailInput,
    diffLines: fileDiff.diffLines,
    diffStats: fileDiff.diffStats,
    exitCode,
    failed,
    filePath: resolved.filePath,
    fullCommand: resolved.fullCommand,
    hasDetail,
    iconName,
    mcpInfo,
    output,
    readLines,
    searchGroups,
    status,
    target: resolved.target,
    titleAttr: resolved.titleAttr,
    verb: resolved.verb,
  };
}
