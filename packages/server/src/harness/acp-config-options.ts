import type {
  ConfigOptionChoiceDto,
  ConfigOptionDto,
  WorkspaceConfigSelection,
} from "../protocol.ts";

/**
 * Normalization of ACP session `configOptions` (`model`, `thinking` /
 * `thought_level`, `mode`, ...) returned by `session/new`, `session/load`,
 * `session/resume`, and `session/set_config_option`. Harnesses differ in
 * envelope shape and id spelling, so everything is parsed defensively and
 * mapped onto the wire DTOs shared with the renderer.
 */

const THINKING_CONFIG_IDS = new Set(["thinking", "thought_level"]);

const asTrimmedString = (value: unknown): string | undefined =>
  typeof value === "string" && value.trim().length > 0
    ? value.trim()
    : undefined;

const asStringArray = (value: unknown): string[] | undefined => {
  if (!Array.isArray(value)) {
    return undefined;
  }
  const items: string[] = [];
  for (const entry of value) {
    const text = asTrimmedString(entry);
    if (text !== undefined) {
      items.push(text);
    }
  }
  return items.length > 0 ? items : undefined;
};

const asChoiceMeta = (
  raw: unknown
): ConfigOptionChoiceDto["meta"] | undefined => {
  if (typeof raw !== "object" || raw === null) {
    return undefined;
  }
  const meta = raw as Record<string, unknown>;
  const thinkingLevels = asStringArray(
    meta.thinking_levels ?? meta.thinkingLevels
  );
  if (thinkingLevels === undefined) {
    return undefined;
  }
  return { thinkingLevels };
};

const asChoice = (raw: unknown): ConfigOptionChoiceDto | null => {
  if (typeof raw !== "object" || raw === null) {
    return null;
  }
  const entry = raw as Record<string, unknown>;
  const value = asTrimmedString(entry.value) ?? asTrimmedString(entry.id);
  if (value === undefined) {
    return null;
  }
  const name = asTrimmedString(entry.name) ?? value;
  const description = asTrimmedString(entry.description);
  const meta = asChoiceMeta(entry._meta ?? entry.meta);
  return {
    value,
    name,
    ...(description !== undefined ? { description } : {}),
    ...(meta !== undefined ? { meta } : {}),
  };
};

const asCurrentValue = (raw: unknown): string | undefined => {
  if (typeof raw === "string") {
    return asTrimmedString(raw);
  }
  if (typeof raw === "number" && Number.isFinite(raw)) {
    return String(raw);
  }
  if (typeof raw === "boolean") {
    return raw ? "true" : "false";
  }
  return undefined;
};

/**
 * Normalizes one raw config option list. Entries without a usable `id` are
 * dropped; choices without a usable value are dropped per option.
 */
export const normalizeConfigOptions = (raw: unknown): ConfigOptionDto[] => {
  if (!Array.isArray(raw)) {
    return [];
  }
  const options: ConfigOptionDto[] = [];
  for (const entry of raw) {
    if (typeof entry !== "object" || entry === null) {
      continue;
    }
    const option = entry as Record<string, unknown>;
    const id = asTrimmedString(option.id);
    if (id === undefined) {
      continue;
    }
    const choices: ConfigOptionChoiceDto[] = [];
    if (Array.isArray(option.options)) {
      for (const rawChoice of option.options) {
        const choice = asChoice(rawChoice);
        if (choice !== null) {
          choices.push(choice);
        }
      }
    }
    const currentValue = asCurrentValue(option.currentValue ?? option.value);
    const meta = asChoiceMeta(option._meta ?? option.meta);
    options.push({
      id,
      name: asTrimmedString(option.name) ?? id,
      ...(currentValue !== undefined ? { currentValue } : {}),
      options: choices,
      ...(meta !== undefined ? { meta } : {}),
    });
  }
  return options;
};

/**
 * Extracts `configOptions` from an ACP result envelope: either
 * `{ configOptions: [...] }` (session/new, session/set_config_option) or a
 * bare option array. Returns an empty list when the harness sends none.
 */
export const extractConfigOptions = (result: unknown): ConfigOptionDto[] => {
  if (Array.isArray(result)) {
    return normalizeConfigOptions(result);
  }
  if (
    typeof result === "object" &&
    result !== null &&
    "configOptions" in result
  ) {
    return normalizeConfigOptions(
      (result as { configOptions?: unknown }).configOptions
    );
  }
  return [];
};

/** True when the option id carries the thinking level selection. */
export const isThinkingConfigId = (configId: string): boolean =>
  THINKING_CONFIG_IDS.has(configId);

/**
 * Derives the live selection (`model`, `thinking`, `mode`) from the current
 * values of normalized config options.
 */
export const selectedFromConfigOptions = (
  options: readonly ConfigOptionDto[]
): WorkspaceConfigSelection => {
  let modelId: string | undefined;
  let thinkingLevel: string | undefined;
  let mode: string | undefined;
  for (const option of options) {
    const value = option.currentValue;
    if (value === undefined) {
      continue;
    }
    if (option.id === "model") {
      modelId = value;
    } else if (isThinkingConfigId(option.id)) {
      thinkingLevel = value;
    } else if (option.id === "mode") {
      mode = value;
    }
  }
  return {
    ...(modelId !== undefined ? { modelId } : {}),
    ...(thinkingLevel !== undefined ? { thinkingLevel } : {}),
    ...(mode !== undefined ? { mode } : {}),
  };
};

/**
 * Returns a new option list whose matching option's `currentValue` is updated,
 * or the original list when the config id is unknown.
 */
export const withConfigValue = (
  options: readonly ConfigOptionDto[],
  configId: string,
  value: string
): readonly ConfigOptionDto[] =>
  options.some((option) => option.id === configId)
    ? options.map((option) =>
        option.id === configId ? { ...option, currentValue: value } : option
      )
    : options;
