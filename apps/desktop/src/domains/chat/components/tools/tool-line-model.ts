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

function formatMcpLabel(rawName: string): string {
  const parts = rawName.slice(5).split("__").filter(Boolean);
  if (parts.length >= 2) {
    const server = parts[0]!.replaceAll(/[_-]+/g, " ");
    const tool = parts.slice(1).join(" ").replaceAll(/[_-]+/g, " ");
    return `${server}: ${tool}`;
  }
  return rawName.slice(5).replaceAll(/[_-]+/g, " ");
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
  if (word.startsWith("mcp__")) return "mcpToolCall";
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
  const hasDetail = Boolean(output || resolved.fullCommand || detailInput);

  return {
    category,
    detailInput,
    exitCode,
    failed,
    filePath: resolved.filePath,
    fullCommand: resolved.fullCommand,
    hasDetail,
    iconName,
    output,
    status,
    target: resolved.target,
    titleAttr: resolved.titleAttr,
    verb: resolved.verb,
  };
}
