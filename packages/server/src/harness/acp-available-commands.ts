import type { AcpAvailableCommandDto } from "../protocol.ts";

/**
 * Normalizes an ACP `available_commands_update` payload onto the DTO the
 * Context pane renders. Harnesses report `[{ name, description }]`; anything
 * malformed is dropped instead of leaking into the UI, and duplicate names
 * keep their first (authoritative) definition.
 */
export const normalizeAvailableCommands = (
  raw: unknown,
  previous: readonly AcpAvailableCommandDto[] = []
): readonly AcpAvailableCommandDto[] => {
  if (!Array.isArray(raw)) {
    return previous;
  }
  const seen = new Set<string>();
  const commands: AcpAvailableCommandDto[] = [];
  for (const entry of raw) {
    if (!entry || typeof entry !== "object") {
      continue;
    }
    const name = (entry as { name?: unknown }).name;
    const description = (entry as { description?: unknown }).description;
    if (typeof name !== "string" || name.trim().length === 0) {
      continue;
    }
    const trimmed = name.trim();
    if (seen.has(trimmed)) {
      continue;
    }
    seen.add(trimmed);
    commands.push({
      description: typeof description === "string" ? description.trim() : "",
      name: trimmed,
    });
  }
  return commands;
};
