import type { ChatToolActivity } from "~/contracts/chat";

type ResultObject = Record<string, unknown>;
export type ToolOutput = { text: string; truncated: boolean };

const cut = "… [truncated]";
const object = (value: unknown): ResultObject =>
  value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as ResultObject)
    : {};
const text = (value: unknown) => (typeof value === "string" ? value : undefined);
const lines = (value: unknown, line: (entry: unknown) => string | undefined) =>
  Array.isArray(value)
    ? value
        .map(line)
        .filter((entry) => entry !== undefined)
        .join("\n")
    : undefined;
const receiptGroups = new Set([
  "assessment",
  "build",
  "mission",
  "onboarding",
  "orchestration",
  "project",
  "script",
  "specify",
  "subagent",
  "verify",
  "work_slice",
  "worker",
]);

const textFields: ReadonlyMap<string, readonly string[]> = new Map([
  ["read", ["content", "text"]],
  ["skill.read", ["content"]],
  ["web_fetch", ["content"]],
  ["bash", ["output"]],
  ["edit", ["diff"]],
  ["hashline_edit", ["diff"]],
  ["apply_patch", ["diff"]],
  ["write", ["diff"]],
  ["verify.diff", ["diff"]],
  ["codedb.context", ["text"]],
  ["codedb.explain", ["text"]],
  ["codedb.callpath", ["text"]],
  ["codedb.symbol", ["text"]],
  ["codedb.callers", ["text"]],
  ["codedb.outline", ["text"]],
  ["codedb.read", ["text", "content"]],
  ["codedb.search", ["text"]],
  ["codedb.status", ["text"]],
  ["codedb.list_dir", ["text"]],
]);

function listOutput(name: string, data: ResultObject) {
  switch (name) {
    case "read":
      return data.binary === true ? "Binary file" : undefined;
    case "write":
      if (typeof data.created === "boolean") return data.created ? "File added" : "File updated";
      return;
    case "ls":
      return (
        lines(data.entries, (entry) => {
          const row = object(entry);
          const file = text(row.name);
          return file === undefined ? undefined : file + (row.kind === "dir" ? "/" : "");
        }) || (Array.isArray(data.entries) ? "Empty directory" : undefined)
      );
    case "find":
      return (
        lines(data.files, text) || (Array.isArray(data.files) ? "No matching files" : undefined)
      );
    case "grep":
      return (
        lines(data.matches, (entry) => {
          const { path, line, text: match } = object(entry);
          return typeof path === "string" && typeof line === "number" && typeof match === "string"
            ? `${path}:${line}: ${match}`
            : undefined;
        }) || (Array.isArray(data.matches) ? "No matches" : undefined)
      );
    case "skill.list":
      return (
        lines(data.skills, (entry) => {
          const { name, description } = object(entry);
          if (typeof name === "string")
            return typeof description === "string" && description
              ? name + " · " + description
              : name;
        }) || (Array.isArray(data.skills) ? "No skills" : undefined)
      );
    case "project.list":
      return (
        lines(data.projects, (entry) => text(object(entry).name)) ||
        (Array.isArray(data.projects) ? "No projects" : undefined)
      );
    case "mission.list":
      return (
        lines(data.missions, (entry) => text(object(entry).title)) ||
        (Array.isArray(data.missions) ? "No missions" : undefined)
      );
    case "onboarding.main_status":
      return (
        lines(data.dirty_entries, text) ||
        (data.dirty_count === 0 ? "Working tree clean" : undefined)
      );
  }
}

function receiptOutput(name: string, data: ResultObject) {
  const reason = text(data.reason) ?? text(data.message) ?? text(data.error);
  if (reason) return reason;
  switch (name) {
    case "verify.commit":
      return [text(data.subject), text(data.body)].filter(Boolean).join("\n\n");
    case "mission.get":
      return [text(data.title), text(object(data.brief).objective)].filter(Boolean).join("\n\n");
    case "subagent.run":
      return text(data.summary);
    case "orchestration.status":
      return (
        lines(data.slices, (entry) => {
          const { title, state } = object(entry);
          if (typeof title === "string")
            return typeof state === "string" ? title + " · " + state.replaceAll("_", " ") : title;
        }) || text(data.graph_state)?.replaceAll("_", " ")
      );
    case "script.manage": {
      const run = object(data.run);
      const output = text(run.output);
      if (output) return output;
      if (typeof run.name === "string" && typeof run.state === "string")
        return run.name + " · " + run.state.replaceAll("_", " ");
      return (
        lines(data.runs, (entry) => {
          const row = object(entry);
          return typeof row.name === "string" && typeof row.state === "string"
            ? row.name + " · " + row.state.replaceAll("_", " ")
            : undefined;
        }) || (Array.isArray(data.runs) ? "No script runs" : undefined)
      );
    }
  }
  if (data.pending_confirmation === true) return "Awaiting confirmation";
  if (data.ready === true) return "Ready for review";
  if (data.submitted === true) return "Submitted";
  if (data.recorded === true) return "Recorded";
  if (data.updated === true) return "Updated";
  if (data.queued === true) return "Queued";
  if (data.staged === true) return "Staged";
  if (data.taken_over === true) return "Taken over by Leader";
  if (data.accepted === true) return "Accepted";
  const status = text(data.status);
  return status ? status.replaceAll("_", " ") : (text(data.name) ?? text(data.summary));
}

// The Host can cut a JSON preview in the middle of a string. Decode the
// available prefix of a known output field, dropping any incomplete escape.
function clippedText(raw: string, fields: readonly string[]) {
  for (const field of fields) {
    const match = new RegExp(
      `[,{]\\s*"${field}"\\s*:\\s*"([^"\\\\]*(?:\\\\(?:u[0-9a-fA-F]{4}|["\\\\/bfnrt])[^"\\\\]*)*)`,
    ).exec(raw);
    if (match) return JSON.parse('"' + match[1] + '"') as string;
  }
}

export function formatToolOutput(tool: ChatToolActivity): ToolOutput | undefined {
  const preview = tool.detail_preview;
  if (!preview || (preview === "Completed" && tool.status === "completed")) return;
  // The Host prefixes the persisted Bash preview with its durable log receipt.
  // Older calls used an unprefixed JSON result.
  const saved =
    tool.name === "bash"
      ? /^(Output ID: run-[0123456789abcdefghjkmnpqrstvwxyz]{12})(?:\n|$)/.exec(preview)
      : null;
  if (saved) {
    const body = preview.slice(saved[0].length);
    const detail = body ? formatPreview(tool, body) : undefined;
    return {
      text: detail?.text ? saved[1] + "\n\n" + detail.text : saved[1],
      truncated: detail?.truncated ?? false,
    };
  }
  return formatPreview(tool, preview);
}

function formatPreview(tool: ChatToolActivity, preview: string): ToolOutput {
  const clipped = preview.endsWith(cut);
  const raw = clipped ? preview.slice(0, -cut.length) : preview;
  if (tool.status === "failed" || tool.status === "interrupted")
    return { text: raw, truncated: clipped };

  const name = tool.name ?? "";
  const canonical = name.startsWith("codedb_") ? name.replace("codedb_", "codedb.") : name;
  const fields = textFields.get(canonical) ?? [];
  const receipt = receiptGroups.has(canonical.split(".")[0]);
  const known =
    fields.length > 0 || receipt || ["ls", "find", "grep", "skill.list"].includes(canonical);
  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    if (!clipped || !raw.startsWith("{")) return { text: raw, truncated: clipped };
    let content = clippedText(raw, fields);
    if (content === undefined && canonical === "read") {
      const anchored = clippedText(raw, ["anchored_content"]);
      // Older archived previews may end before the duplicate plain content field.
      content = anchored
        ?.split("\n")
        .slice(1)
        .map((line) => line.replace(/^\d+:/, ""))
        .join("\n");
    }
    return { text: content ?? (known ? "" : raw), truncated: true };
  }
  if (typeof value === "string") return { text: value, truncated: clipped };
  const data = object(value);
  const content = fields.map((key) => text(data[key])).find((value) => value !== undefined);
  const display =
    content ??
    listOutput(canonical, data) ??
    (receipt ? receiptOutput(canonical, data) : undefined);
  return {
    text:
      display ??
      (receipt ? "Result available in Context Inspector" : JSON.stringify(value, null, 2)),
    truncated: clipped || data.truncated === true,
  };
}
