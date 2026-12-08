import type { JsonSchema } from "effect";

/**
 * Compacts Effect-produced JSON Schemas into the subset that harness function
 * declarations accept.
 *
 * Gemini and Antigravity reject or truncate schemas that use tagged unions
 * (`anyOf` / `oneOf`), nullable branches, and non-string `enum` values, so
 * `toAdvertisedJsonSchema` flattens a union of object alternatives into one
 * object, drops `null` branches, and keeps only string enumerations. The
 * rewrite is intentionally lossy: it targets LLM-facing declarations, not
 * validation.
 */

export type AdvertisedJsonSchema = JsonSchema.JsonSchema;

const isRecord = (value: unknown): value is AdvertisedJsonSchema =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/**
 * Effect encodes `Infinity` / `NaN` as string sentinels beside the numeric
 * type; those branches are noise in a declaration and are dropped.
 */
const NON_FINITE_SENTINELS = new Set(["Infinity", "-Infinity", "NaN"]);

const isNullBranch = (branch: AdvertisedJsonSchema): boolean =>
  branch.type === "null" || branch.const === null;

const isEmptyEnum = (value: unknown): boolean =>
  Array.isArray(value) && value.length === 0;

const isSentinelOnly = (value: unknown): boolean =>
  Array.isArray(value) &&
  value.length > 0 &&
  value.every(
    (entry) => typeof entry === "string" && NON_FINITE_SENTINELS.has(entry)
  );

const isNonFiniteSentinelBranch = (branch: AdvertisedJsonSchema): boolean =>
  isSentinelOnly(branch.enum) ||
  (typeof branch.const === "string" && NON_FINITE_SENTINELS.has(branch.const));

const stringEnumValues = (
  schema: AdvertisedJsonSchema
): readonly string[] | null => {
  const values = schema.enum;
  if (!Array.isArray(values) || values.length === 0) {
    return null;
  }
  const strings = values.filter(
    (value): value is string => typeof value === "string"
  );
  return strings.length === values.length ? strings : null;
};

const uniqueStrings = (values: readonly string[]): readonly string[] => [
  ...new Set(values),
];

const isObjectBranch = (branch: AdvertisedJsonSchema): boolean =>
  branch.type === "object" ||
  (branch.type === undefined && isRecord(branch.properties));

const requiredKeys = (branch: AdvertisedJsonSchema): readonly string[] => {
  const keys = branch.required;
  if (!Array.isArray(keys)) {
    return [];
  }
  return keys.filter((key): key is string => typeof key === "string");
};

/** Flattens divergence between branch schemas that describe the same property. */
const mergeProperty = (
  schemas: readonly AdvertisedJsonSchema[]
): AdvertisedJsonSchema => {
  const first = schemas[0] ?? {};
  const identical = schemas.every(
    (schema) => JSON.stringify(schema) === JSON.stringify(first)
  );
  if (identical) {
    return first;
  }
  const enums = schemas.map(stringEnumValues);
  if (enums.every((values): values is readonly string[] => values !== null)) {
    return { enum: uniqueStrings(enums.flat()), type: "string" };
  }
  return first;
};

/** Collapses a tagged union of object alternatives into one object schema. */
const mergeObjectBranches = (
  branches: readonly AdvertisedJsonSchema[]
): AdvertisedJsonSchema => {
  const perKey = new Map<string, AdvertisedJsonSchema[]>();
  for (const branch of branches) {
    const properties = isRecord(branch.properties) ? branch.properties : {};
    for (const [key, value] of Object.entries(properties)) {
      if (!isRecord(value)) {
        continue;
      }
      const collected = perKey.get(key) ?? [];
      collected.push(value);
      perKey.set(key, collected);
    }
  }

  const properties: AdvertisedJsonSchema = {};
  for (const [key, schemas] of perKey) {
    properties[key] = mergeProperty(schemas);
  }

  // A key is required only where every alternative requires it.
  const requiredSets = branches.map((branch) => new Set(requiredKeys(branch)));
  const required = [...perKey.keys()].filter((key) =>
    requiredSets.every((keys) => keys.has(key))
  );

  return {
    additionalProperties: branches.every(
      (branch) => branch.additionalProperties !== false
    ),
    properties,
    ...(required.length === 0 ? {} : { required }),
    type: "object",
  };
};

/** Keeps one representative when every branch resolves to the same JSON type. */
const mergeSameType = (
  branches: readonly AdvertisedJsonSchema[],
  type: string
): AdvertisedJsonSchema => {
  const first = branches[0] ?? {};
  const enums = branches.map(stringEnumValues);
  if (
    type === "string" &&
    enums.every((values): values is readonly string[] => values !== null)
  ) {
    return { enum: uniqueStrings(enums.flat()), type: "string" };
  }
  return first;
};

const commonType = (
  branches: readonly AdvertisedJsonSchema[]
): string | null => {
  let shared: string | null = null;
  for (const branch of branches) {
    const { type } = branch;
    if (typeof type !== "string") {
      return null;
    }
    if (shared === null) {
      shared = type;
    } else if (shared !== type) {
      return null;
    }
  }
  return shared;
};

const flattenBranches = (
  branches: readonly AdvertisedJsonSchema[]
): AdvertisedJsonSchema => {
  const visible = branches.filter(
    (branch) => !isNullBranch(branch) && !isNonFiniteSentinelBranch(branch)
  );
  if (visible.length === 0) {
    // Every alternative was nullable or a sentinel: the remaining shape is open.
    return {};
  }
  const [single] = visible;
  if (visible.length === 1 && single !== undefined) {
    return single;
  }
  if (visible.every(isObjectBranch)) {
    return mergeObjectBranches(visible);
  }
  const type = commonType(visible);
  if (type !== null) {
    return mergeSameType(visible, type);
  }
  // A union across different JSON types cannot be one declaration; keep it
  // explicit rather than silently narrowing what the tool accepts.
  return { anyOf: visible };
};

const advertisedType = (
  type: unknown
): string | readonly string[] | undefined => {
  if (Array.isArray(type)) {
    const types = type.filter(
      (entry): entry is string => typeof entry === "string" && entry !== "null"
    );
    if (types.length === 0) {
      return undefined;
    }
    return types.length === 1 ? types[0] : types;
  }
  return typeof type === "string" ? type : undefined;
};

/**
 * Normalizes `type` / `enum` / `const` for harness compatibility: nullable type
 * arrays lose `"null"`, non-string enums are removed, and a string `const`
 * becomes a single-value enum because `const` is not part of the declaration
 * subset.
 */
const normalizeValueKeywords = (
  schema: AdvertisedJsonSchema
): AdvertisedJsonSchema => {
  const {
    const: constValue,
    enum: enumValues,
    type: rawType,
    ...rest
  } = schema;
  const normalized: AdvertisedJsonSchema = { ...rest };
  const type = advertisedType(rawType);
  if (type !== undefined) {
    normalized.type = type;
  }

  if (Array.isArray(enumValues)) {
    const strings = enumValues.filter(
      (value): value is string => typeof value === "string"
    );
    const typeAcceptsStrings = type === undefined || type === "string";
    if (strings.length > 0 && typeAcceptsStrings) {
      normalized.enum = strings;
      normalized.type ??= "string";
    }
  }

  if (typeof constValue === "string") {
    normalized.enum = [constValue];
    normalized.type = "string";
  }

  return normalized;
};

const transformKeyword = (key: string, value: unknown): unknown => {
  switch (key) {
    case "properties":
    case "$defs":
    case "definitions": {
      if (!isRecord(value)) {
        return value;
      }
      const mapped: AdvertisedJsonSchema = {};
      for (const [name, nested] of Object.entries(value)) {
        mapped[name] = isRecord(nested)
          ? toAdvertisedJsonSchema(nested)
          : nested;
      }
      return mapped;
    }
    case "items":
    case "additionalProperties": {
      if (Array.isArray(value)) {
        return value.map((entry) =>
          isRecord(entry) ? toAdvertisedJsonSchema(entry) : entry
        );
      }
      return isRecord(value) ? toAdvertisedJsonSchema(value) : value;
    }
    case "allOf":
    case "prefixItems": {
      if (!Array.isArray(value)) {
        return value;
      }
      return value.map((entry) =>
        isRecord(entry) ? toAdvertisedJsonSchema(entry) : entry
      );
    }
    default: {
      return value;
    }
  }
};

/** The union branches of a schema, preferring `anyOf` when both are present. */
const readUnionBranches = (
  schema: AdvertisedJsonSchema
): readonly unknown[] | null => {
  if (Array.isArray(schema.anyOf)) {
    return schema.anyOf;
  }
  if (Array.isArray(schema.oneOf)) {
    return schema.oneOf;
  }
  return null;
};

/**
 * Rewrites `schema` into an LLM-facing declaration: tagged unions collapse into
 * a single object, `null` and non-finite sentinel branches disappear, and only
 * string enumerations survive.
 */
export const toAdvertisedJsonSchema = (
  schema: AdvertisedJsonSchema
): AdvertisedJsonSchema => {
  const union = readUnionBranches(schema);

  const keywordless: AdvertisedJsonSchema = {};
  for (const [key, value] of Object.entries(schema)) {
    if (key === "anyOf" || key === "oneOf") {
      continue;
    }
    keywordless[key] = transformKeyword(key, value);
  }
  const normalized = normalizeValueKeywords(keywordless);
  if (union === null) {
    return normalized;
  }

  const branches = union
    .filter(isRecord)
    .filter((branch) => !isEmptyEnum(branch.enum))
    .map(toAdvertisedJsonSchema);
  return { ...flattenBranches(branches), ...normalized };
};
