import fs from "node:fs";
import path from "node:path";

import type {
  AcpAvailableCommandDto,
  BlockDto,
  MissionPhase,
  TurnSummaryDto,
  WorkspaceContextDto,
  WorkspaceContextItemDto,
  WorkspaceContextItemKind,
  WorkspaceContextSegmentDto,
  WorkspaceContextUsageDto,
  WorkspaceHistoryItemDto,
  WorkspaceHistoryRole,
} from "../protocol.ts";

/**
 * Context (**Standard Memory**) discovery for the Inspector.
 *
 * Everything here is real: repo instruction files and declarative project
 * config are read from the workspace directory with bounded previews, the
 * role brief comes from the persisted workspace row, ACP commands come from
 * the hub's live `available_commands_update` cache, and history is derived
 * from the canonical SQLite `turns` / `blocks`. Token shares are explicitly
 * estimated because ACP `usage_update` only reports a total `used`/`size`.
 */

/** Repo-level instruction files, in the order they bind. */
const INSTRUCTION_FILES = ["AGENTS.md", "CLAUDE.md", "GEMINI.md"] as const;

/** Character cap on an inline accordion body. */
const PREVIEW_CHARS = 1200;
/** Never read more than this from one file (a repo may hold huge logs). */
const MAX_SOURCE_BYTES = 256_000;
/** Bounded directory listings so one huge folder cannot stall the pane. */
const MAX_LISTED_ENTRIES = 50;
/** History preview cap, mirroring the timeline's single-line summaries. */
const HISTORY_PREVIEW_CHARS = 160;

interface SourceSpec {
  readonly kind: WorkspaceContextItemKind;
  readonly label: string;
  readonly path: string;
  readonly detail: string | null;
}

const isDirectory = (absolutePath: string): boolean => {
  try {
    return fs.statSync(absolutePath).isDirectory();
  } catch {
    return false;
  }
};

const isFile = (absolutePath: string): boolean => {
  try {
    return fs.statSync(absolutePath).isFile();
  } catch {
    return false;
  }
};

const listDirectory = (root: string, relativeDir: string) => {
  try {
    return fs.readdirSync(path.join(root, relativeDir), {
      withFileTypes: true,
    });
  } catch {
    return [];
  }
};

/** Sorted regular files directly inside one workspace directory. */
const listFiles = (root: string, relativeDir: string): readonly string[] =>
  listDirectory(root, relativeDir)
    .filter((entry) => entry.isFile())
    .map((entry) => `${relativeDir}/${entry.name}`)
    .sort((left, right) => (left < right ? -1 : 1))
    .slice(0, MAX_LISTED_ENTRIES);

/** `<dir>/<name>/SKILL.md` files, one per discovered skill folder. */
const listSkillFiles = (root: string, relativeDir: string): readonly string[] =>
  listDirectory(root, relativeDir)
    .filter(
      (entry) =>
        entry.isDirectory() &&
        isFile(path.join(root, relativeDir, entry.name, "SKILL.md"))
    )
    .map((entry) => `${relativeDir}/${entry.name}/SKILL.md`)
    .sort((left, right) => (left < right ? -1 : 1))
    .slice(0, MAX_LISTED_ENTRIES);

/**
 * Every file-backed **System** source the workspace declares: repo
 * instructions, `.sakti/` declarative config (scripts, rules, skills,
 * commands), and `.agents/` skills and commands.
 */
const discoverSources = (root: string): readonly SourceSpec[] => {
  const sources: SourceSpec[] = [];
  for (const file of INSTRUCTION_FILES) {
    if (isFile(path.join(root, file))) {
      sources.push({
        detail: "Repo instruction",
        kind: "instruction",
        label: file,
        path: file,
      });
    }
  }
  if (isFile(path.join(root, ".sakti", "scripts.json"))) {
    sources.push({
      detail: ".sakti",
      kind: "project_config",
      label: "scripts.json",
      path: ".sakti/scripts.json",
    });
  }
  for (const file of listFiles(root, ".sakti/rules")) {
    sources.push({
      detail: ".sakti/rules",
      kind: "rule",
      label: path.posix.basename(file),
      path: file,
    });
  }
  for (const file of listSkillFiles(root, ".sakti/skills")) {
    sources.push({
      detail: ".sakti/skills",
      kind: "skill",
      label: file.split("/").at(-2) ?? file,
      path: file,
    });
  }
  for (const file of listFiles(root, ".sakti/commands")) {
    sources.push({
      detail: ".sakti/commands",
      kind: "command",
      label: path.posix.basename(file),
      path: file,
    });
  }
  for (const file of listSkillFiles(root, ".agents/skills")) {
    sources.push({
      detail: ".agents/skills",
      kind: "skill",
      label: file.split("/").at(-2) ?? file,
      path: file,
    });
  }
  for (const file of listFiles(root, ".agents/commands")) {
    sources.push({
      detail: ".agents/commands",
      kind: "command",
      label: path.posix.basename(file),
      path: file,
    });
  }
  return sources;
};

interface BoundedSource {
  readonly chars: number;
  readonly preview: string;
  readonly truncated: boolean;
  readonly detail: string | null;
}

/** Reads at most `MAX_SOURCE_BYTES` and keeps a bounded preview. */
const readBoundedSource = (absolutePath: string): BoundedSource | null => {
  let size: number;
  try {
    const stat = fs.statSync(absolutePath);
    if (!stat.isFile()) {
      return null;
    }
    size = stat.size;
  } catch {
    return null;
  }
  if (size > MAX_SOURCE_BYTES) {
    return {
      chars: size,
      detail: `larger than ${MAX_SOURCE_BYTES} bytes — open the file`,
      preview: "",
      truncated: true,
    };
  }
  let text: string;
  try {
    text = fs.readFileSync(absolutePath, "utf-8");
  } catch {
    return null;
  }
  return {
    chars: text.length,
    detail: null,
    preview: text.slice(0, PREVIEW_CHARS),
    truncated: text.length > PREVIEW_CHARS,
  };
};

const fileItem = (
  root: string,
  spec: SourceSpec
): WorkspaceContextItemDto | null => {
  const bounded = readBoundedSource(path.join(root, spec.path));
  if (bounded === null) {
    return null;
  }
  return {
    chars: bounded.chars,
    detail: bounded.detail ?? spec.detail,
    id: `${spec.kind}:${spec.path}`,
    kind: spec.kind,
    label: spec.label,
    path: spec.path,
    preview: bounded.preview,
    truncated: bounded.truncated,
  };
};

/**
 * The active Sakti role brief: **Plan** context for project workspaces, or
 * the Mission's goal plus approved spec summary for a worktree.
 */
const roleBriefItem = (input: {
  readonly kind: "plan" | "mission";
  readonly name: string;
  readonly phase: MissionPhase;
  readonly goal: string | null;
  readonly specSummary: string | null;
}): WorkspaceContextItemDto => {
  const body =
    input.kind === "plan"
      ? [
          "Role: Plan",
          `Workspace: ${input.name}`,
          "",
          "You plan work in the project root and delegate implementation to isolated Missions.",
          "Tools: create_mission, list_missions, get_mission.",
          "Run project scripts from the Run menu; Missions never share this folder.",
          "Keep specifications, approvals, and reviews explicit before delegating.",
        ].join("\n")
      : [
          "Role: Mission",
          `Workspace: ${input.name}`,
          `Phase: ${input.phase}`,
          "",
          `Goal: ${input.goal ?? "(no goal recorded)"}`,
          "",
          "Approved spec summary:",
          input.specSummary ?? "(no spec summary recorded)",
        ].join("\n");
  return {
    chars: body.length,
    detail: input.kind === "plan" ? "plan" : `mission · ${input.phase}`,
    id: "role_brief",
    kind: "role_brief",
    label: input.kind === "plan" ? "Plan role brief" : "Mission role brief",
    path: null,
    preview: body.slice(0, PREVIEW_CHARS),
    truncated: body.length > PREVIEW_CHARS,
  };
};

/** ACP commands reported through `available_commands_update` for the workspace. */
const commandItems = (
  commands: readonly AcpAvailableCommandDto[]
): readonly WorkspaceContextItemDto[] =>
  commands.map((command) => {
    const body =
      command.description.length === 0
        ? `/${command.name}`
        : `/${command.name}\n${command.description}`;
    return {
      chars: body.length,
      detail:
        command.description.length === 0 ? "/command" : command.description,
      id: `acp_command:${command.name}`,
      kind: "acp_command",
      label: `/${command.name}`,
      path: null,
      preview: body,
      truncated: false,
    };
  });

const collapseWhitespace = (text: string): string =>
  text.replace(/\s+/gu, " ").trim();

const previewOf = (text: string): string => {
  const collapsed = collapseWhitespace(text);
  return collapsed.length > HISTORY_PREVIEW_CHARS
    ? `${collapsed.slice(0, HISTORY_PREVIEW_CHARS)}…`
    : collapsed;
};

interface HistoryBlockEntry {
  readonly role: WorkspaceHistoryRole;
  readonly label: string;
  readonly text: string;
}

/** Maps one canonical block onto a History accordion; null = not shown. */
const historyEntryForBlock = (block: BlockDto): HistoryBlockEntry | null => {
  const payload = block.payload;
  switch (payload.kind) {
    case "text": {
      return { label: "ASSISTANT", role: "assistant", text: payload.text };
    }
    case "thinking": {
      return { label: "THINKING", role: "assistant", text: payload.text };
    }
    case "tool_call": {
      const output = payload.output === undefined ? "" : `\n${payload.output}`;
      return {
        label: `TOOL · ${payload.toolKind}`,
        role: "tool",
        text: `${payload.title}${output}`,
      };
    }
    case "notice": {
      const compaction = payload.label.toLowerCase().includes("compact");
      return {
        label: compaction ? "COMPACTION" : "NOTICE",
        role: "notice",
        text:
          payload.detail === undefined
            ? payload.label
            : `${payload.label} — ${payload.detail}`,
      };
    }
    case "turn_error": {
      return { label: "TURN ERROR", role: "notice", text: payload.message };
    }
    default: {
      return null;
    }
  }
};

/**
 * Canonical history entries from SQLite `turns` + `blocks`, oldest first. The
 * user prompt, each assistant/tool payload, and `/compact` notice dividers
 * carry their real character counts so the usage split stays honest.
 */
const buildHistory = (
  turns: readonly TurnSummaryDto[]
): readonly WorkspaceHistoryItemDto[] => {
  const items: WorkspaceHistoryItemDto[] = [];
  const chronological = [...turns].sort((left, right) => left.seq - right.seq);
  for (const turn of chronological) {
    const userText = turn.userText.trim();
    if (userText.length > 0) {
      items.push({
        chars: userText.length,
        id: `${turn.id}:user`,
        label: "USER",
        payload: userText,
        payloadKind: "text",
        preview: previewOf(userText),
        role: "user",
        status: turn.status,
        turnId: turn.id,
        turnSeq: turn.seq,
      });
    }
    const blocks = [...turn.blocks]
      .filter(
        (block) => block.status === "settled" || block.payload.kind === "text"
      )
      .sort((left, right) => left.seq - right.seq);
    for (const block of blocks) {
      const entry = historyEntryForBlock(block);
      if (entry === null || entry.text.trim().length === 0) {
        continue;
      }
      const payload = JSON.stringify(block.payload);
      items.push({
        chars: payload.length,
        id: `${turn.id}:${block.id}`,
        label: entry.label,
        payload,
        payloadKind: "json",
        preview: previewOf(entry.text),
        role: entry.role,
        status: block.status,
        turnId: turn.id,
        turnSeq: turn.seq,
      });
    }
  }
  return items;
};

const sumChars = (values: readonly { readonly chars: number }[]): number =>
  values.reduce((total, value) => total + value.chars, 0);

const tokensFor = (chars: number, totalChars: number, used: number): number =>
  totalChars === 0 || used <= 0 ? 0 : Math.round((used * chars) / totalChars);

/**
 * Splits the live ACP total across discovered System / User / Assistant+Tools
 * characters. `used`/`size` stay verbatim ACP values; only the split is an
 * estimate, and the DTO says so.
 */
const estimateUsage = (input: {
  readonly usage: {
    readonly used: number | null;
    readonly size: number | null;
  } | null;
  readonly systemChars: number;
  readonly userChars: number;
  readonly assistantChars: number;
}): WorkspaceContextUsageDto => {
  const used = input.usage?.used ?? null;
  const size = input.usage?.size ?? null;
  const totalChars = input.systemChars + input.userChars + input.assistantChars;
  const total = used ?? 0;
  const segments: WorkspaceContextSegmentDto[] = [
    {
      chars: input.systemChars,
      id: "system",
      label: "System",
      tokens: tokensFor(input.systemChars, totalChars, total),
    },
    {
      chars: input.userChars,
      id: "user",
      label: "User",
      tokens: tokensFor(input.userChars, totalChars, total),
    },
    {
      chars: input.assistantChars,
      id: "assistant",
      label: "Assistant / Tools",
      tokens: tokensFor(input.assistantChars, totalChars, total),
    },
  ];
  return { estimated: true, segments, size, used };
};

export interface WorkspaceContextInput {
  readonly workspaceId: string;
  readonly name: string;
  readonly kind: "plan" | "mission";
  readonly phase: MissionPhase;
  readonly root: string;
  readonly goal: string | null;
  readonly specSummary: string | null;
  readonly turns: readonly TurnSummaryDto[];
  readonly availableCommands: readonly AcpAvailableCommandDto[];
  readonly usage: {
    readonly used: number | null;
    readonly size: number | null;
  } | null;
}

/**
 * Assembles the whole **Context** (Standard Memory) payload for one
 * workspace. Unreadable or missing source files degrade to fewer System
 * items instead of failing the request.
 */
export const buildWorkspaceContext = (
  input: WorkspaceContextInput
): WorkspaceContextDto => {
  const system: WorkspaceContextItemDto[] = [];
  if (isDirectory(input.root)) {
    for (const spec of discoverSources(input.root)) {
      const item = fileItem(input.root, spec);
      if (item !== null) {
        system.push(item);
      }
    }
  }
  system.push(roleBriefItem(input));
  system.push(...commandItems(input.availableCommands));

  const history = buildHistory(input.turns);
  const systemChars = sumChars(system);
  const userChars = sumChars(history.filter((item) => item.role === "user"));
  const assistantChars = sumChars(
    history.filter((item) => item.role !== "user")
  );

  return {
    availableCommands: input.availableCommands,
    history,
    historyChars: sumChars(history),
    kind: input.kind,
    name: input.name,
    root: input.root,
    system,
    systemChars,
    usage: estimateUsage({
      assistantChars,
      systemChars,
      usage: input.usage,
      userChars,
    }),
    workspaceId: input.workspaceId,
  };
};
