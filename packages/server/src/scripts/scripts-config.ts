import fs from "node:fs";
import path from "node:path";

import type { ScriptLaunchDto, ScriptMode } from "../protocol.ts";

/**
 * `.agents/sakti.json` (falling back to the legacy `.agents/scripts.json`)
 * declares workspace-scoped run scripts. Two shapes are accepted for the
 * `scripts` property:
 *
 *   { "scripts": { "check": "pnpm check", "server": "vite dev" } }
 *   { "scripts": [{ "name": "check", "command": "pnpm check", "cwd": "apps/web" }] }
 *
 * Invalid entries are skipped, never thrown, so one bad declaration cannot
 * break the Run menu for every other script.
 */

const MAX_SCRIPTS = 32;

const asTrimmedNonEmptyString = (value: unknown): string | null =>
  typeof value === "string" && value.trim().length > 0 ? value.trim() : null;

const SERVICE_SCRIPT_PATTERN =
  /^(?:dev|serve|start|watch)(?:$|\s|[-_:])/iu;

export const resolveScriptMode = (
  script: Pick<ScriptLaunchDto, "command" | "mode" | "name">
): ScriptMode => {
  if (script.mode === "service" || script.mode === "task") {
    return script.mode;
  }
  if (
    SERVICE_SCRIPT_PATTERN.test(script.name.trim()) ||
    /\b(?:dev|serve|watch)\b/iu.test(script.command)
  ) {
    return "service";
  }
  return "task";
};

const parseEntry = (
  name: unknown,
  commandOrEntry: unknown
): ScriptLaunchDto | null => {
  const scriptName = asTrimmedNonEmptyString(name);
  if (scriptName === null) {
    return null;
  }
  if (typeof commandOrEntry === "string") {
    const command = commandOrEntry.trim();
    return command.length === 0 ? null : { command, name: scriptName };
  }
  if (typeof commandOrEntry === "object" && commandOrEntry !== null) {
    const entry = commandOrEntry as {
      command?: unknown;
      cwd?: unknown;
      mode?: unknown;
    };
    const command = asTrimmedNonEmptyString(entry.command);
    if (command === null) {
      return null;
    }
    const cwd = asTrimmedNonEmptyString(entry.cwd);
    const mode: ScriptMode | undefined =
      entry.mode === "service" || entry.mode === "task" ? entry.mode : undefined;
    return {
      command,
      ...(cwd !== null ? { cwd } : {}),
      ...(mode !== undefined ? { mode } : {}),
      name: scriptName,
    };
  }
  return null;
};

export const parseScriptsConfig = (
  raw: unknown
): readonly ScriptLaunchDto[] => {
  if (typeof raw !== "object" || raw === null) {
    return [];
  }
  const { scripts } = raw as { scripts?: unknown };
  const entries: ScriptLaunchDto[] = [];
  if (Array.isArray(scripts)) {
    for (const item of scripts) {
      if (typeof item !== "object" || item === null) {
        continue;
      }
      const entry = parseEntry((item as { name?: unknown }).name, item);
      if (entry !== null) {
        entries.push(entry);
      }
      if (entries.length >= MAX_SCRIPTS) {
        break;
      }
    }
    return entries;
  }
  if (typeof scripts === "object" && scripts !== null) {
    for (const [name, commandOrEntry] of Object.entries(scripts)) {
      const entry = parseEntry(name, commandOrEntry);
      if (entry !== null) {
        entries.push(entry);
      }
      if (entries.length >= MAX_SCRIPTS) {
        break;
      }
    }
  }
  return entries;
};

/** Config file candidates, newest name first; the first readable one wins. */
const CONFIG_FILE_CANDIDATES = ["sakti.json", "scripts.json"] as const;

/**
 * First parsed JSON of `.agents/sakti.json`, else the legacy
 * `.agents/scripts.json`, else null. Malformed candidates are skipped, so a
 * broken new file still finds the old one.
 */
export const readProjectConfigRaw = (dir: string): unknown | null => {
  for (const file of CONFIG_FILE_CANDIDATES) {
    let content: string;
    try {
      content = fs.readFileSync(path.join(dir, ".agents", file), "utf-8");
    } catch {
      continue;
    }
    try {
      return JSON.parse(content) as unknown;
    } catch {
      continue;
    }
  }
  return null;
};

/**
 * Reads the project's run scripts from `.agents/sakti.json` (legacy:
 * `.agents/scripts.json`); returns [] when no file is found.
 */
export const readScriptsConfig = (dir: string): readonly ScriptLaunchDto[] => {
  const raw = readProjectConfigRaw(dir);
  return raw === null ? [] : parseScriptsConfig(raw);
};

export interface WorktreeSetupCommand {
  readonly command: string;
  readonly cwd?: string;
}

export const parseWorktreeSetup = (raw: unknown): WorktreeSetupCommand | null => {
  if (typeof raw !== "object" || raw === null) {
    return null;
  }
  const { worktreeSetup } = raw as { worktreeSetup?: unknown };
  if (typeof worktreeSetup === "string") {
    const command = asTrimmedNonEmptyString(worktreeSetup);
    return command === null ? null : { command };
  }
  if (typeof worktreeSetup === "object" && worktreeSetup !== null) {
    const entry = worktreeSetup as { command?: unknown; cwd?: unknown };
    const command = asTrimmedNonEmptyString(entry.command);
    if (command === null) {
      return null;
    }
    const cwd = asTrimmedNonEmptyString(entry.cwd);
    return cwd === null ? { command } : { command, cwd };
  }
  return null;
};

/**
 * The `"worktreeSetup"` entry of `.agents/sakti.json` (legacy:
 * `.agents/scripts.json`), run when Sakti creates a worktree:
 * `"worktreeSetup": "bun install"` or
 * `"worktreeSetup": { "command": "bun install", "cwd": "apps/web" }`.
 * Null when no file is found or it declares no setup.
 */
export const readWorktreeSetup = (dir: string): WorktreeSetupCommand | null => {
  const raw = readProjectConfigRaw(dir);
  return raw === null ? null : parseWorktreeSetup(raw);
};
