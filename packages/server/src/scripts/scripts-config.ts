import fs from "node:fs";
import path from "node:path";

import type { ScriptLaunchDto } from "../protocol.ts";

/**
 * `.agents/scripts.json` declares workspace-scoped run scripts. Two shapes are
 * accepted:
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
    const entry = commandOrEntry as { command?: unknown; cwd?: unknown };
    const command = asTrimmedNonEmptyString(entry.command);
    if (command === null) {
      return null;
    }
    const cwd = asTrimmedNonEmptyString(entry.cwd);
    return cwd === null
      ? { command, name: scriptName }
      : { command, cwd, name: scriptName };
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

/**
 * Reads `.agents/scripts.json` from `dir`; returns [] when the file is missing
 * or unreadable.
 */
export const readScriptsConfig = (dir: string): readonly ScriptLaunchDto[] => {
  const configPath = path.join(dir, ".agents", "scripts.json");
  let content: string;
  try {
    content = fs.readFileSync(configPath, "utf-8");
  } catch {
    return [];
  }
  try {
    return parseScriptsConfig(JSON.parse(content) as unknown);
  } catch {
    return [];
  }
};
