import type { DatabaseSync } from "node:sqlite";

import { normalizeConfigOptions } from "../harness/acp-config-options.ts";
import type { RegisteredProviderSpec } from "../harness/harness-contracts.ts";
import {
  DEFAULT_PROFILE_ID,
  normalizeProfileRoles,
} from "../profiles/profile-roles.ts";
import type {
  ConfigOptionDto,
  HarnessSettingsDto,
  ProfileDto,
  ProfileRoles,
} from "../protocol.ts";

/**
 * SQLite access for Profiles, app settings, and per-harness settings
 * (Ticket 06). Kept out of `HistoryStore.layer` so the service body stays a
 * thin Effect shell: every function here is synchronous and already inside a
 * `runDb` transaction from the caller.
 */

/** Raw `profiles` row (snake_case, as `node:sqlite` returns it). */
interface ProfileRow {
  readonly id: string;
  readonly name: string;
  readonly is_builtin: number;
  readonly roles_json: string;
  readonly created_at: string;
  readonly updated_at: string;
}

/** Tolerant JSON decode for stored settings; malformed values read `null`. */
const parseJson = (raw: string | null): unknown => {
  if (raw === null) {
    return null;
  }
  try {
    return JSON.parse(raw) as unknown;
  } catch {
    return null;
  }
};

const nowIso = (): string => new Date().toISOString();

const toProfileDto = (row: ProfileRow): ProfileDto => ({
  createdAt: row.created_at,
  id: row.id,
  isBuiltin: row.is_builtin === 1,
  name: row.name,
  roles: normalizeProfileRoles(parseJson(row.roles_json)),
  updatedAt: row.updated_at,
});

/** Raw `registered_providers` row (snake_case, as `node:sqlite` returns it). */
interface RegisteredProviderRow {
  readonly id: string;
  readonly label: string;
  readonly source: "builtin" | "registry" | "custom";
  readonly registry_agent_id: string | null;
  readonly command: string;
  readonly args_json: string;
  readonly dialect_id: string;
  readonly verified: number;
  readonly installable: number;
  readonly created_at: string | null;
  readonly updated_at: string | null;
}

/** Stored `args_json` as a plain string array; malformed values read `[]`. */
const parseArgsJson = (raw: string): readonly string[] => {
  const parsed = parseJson(raw);
  if (!Array.isArray(parsed)) {
    return [];
  }
  return parsed.filter((arg): arg is string => typeof arg === "string");
};

const toProviderSpec = (
  row: RegisteredProviderRow
): RegisteredProviderSpec => ({
  args: parseArgsJson(row.args_json),
  command: row.command,
  dialectId: row.dialect_id,
  id: row.id,
  installable: row.installable === 1,
  label: row.label,
  ...(row.registry_agent_id === null
    ? {}
    : { registryAgentId: row.registry_agent_id }),
  source: row.source,
  verified: row.verified === 1,
});

export interface ProfileStore {
  readonly listProfiles: () => readonly ProfileDto[];
  readonly getProfile: (profileId: string) => ProfileDto | null;
  readonly getActiveProfile: () => ProfileDto | null;
  readonly setActiveProfileId: (profileId: string) => boolean;
  readonly createProfile: (input: {
    readonly name: string;
    readonly roles: ProfileRoles;
    readonly isBuiltin?: boolean | undefined;
  }) => ProfileDto;
  readonly updateProfile: (input: {
    readonly profileId: string;
    readonly name?: string | undefined;
    readonly roles?: ProfileRoles | undefined;
  }) => ProfileDto | null;
  readonly deleteProfile: (profileId: string) => boolean;
  readonly harnessSettings: () => readonly HarnessSettingsDto[];
  readonly setHarnessBinaryPath: (input: {
    readonly harnessId: string;
    readonly binaryPath: string | null;
  }) => void;
  readonly setHarnessCatalog: (input: {
    readonly harnessId: string;
    readonly configOptions: readonly ConfigOptionDto[];
  }) => void;
  readonly getWorkspaceOverridesProfile: (workspaceId: string) => boolean;
  readonly setWorkspaceOverridesProfile: (input: {
    readonly workspaceId: string;
    readonly overrides: boolean;
  }) => void;
  readonly setWorkspaceRoleConfig: (input: {
    readonly workspaceId: string;
    readonly harnessId: string | null;
    readonly modelId: string | null;
    readonly thinkingLevel: string | null;
  }) => void;
  /** Every registered ACP provider, built-ins first, ordered by creation. */
  readonly listRegisteredProviders: () => readonly RegisteredProviderSpec[];
  /** Upserts one registered provider by id. */
  readonly upsertRegisteredProvider: (spec: RegisteredProviderSpec) => void;
  /**
   * Deletes one registered provider; built-ins are refused. False when the
   * id is unknown or the provider is built-in.
   */
  readonly deleteRegisteredProvider: (providerId: string) => boolean;
}

const PROFILE_ORDER = "ORDER BY is_builtin DESC, created_at ASC, id ASC";

/**
 * SQLite CRUD for registered ACP providers (`registered_providers`,
 * migration 11), split out of `createProfileStore` so each store stays
 * focused. Built-ins refuse deletion here as a safety net; the Settings
 * surface surfaces the reason before the store is reached.
 */
const createRegisteredProviderStore = (
  sqlite: DatabaseSync
): Pick<
  ProfileStore,
  | "deleteRegisteredProvider"
  | "listRegisteredProviders"
  | "upsertRegisteredProvider"
> => ({
  deleteRegisteredProvider: (providerId) => {
    const row = sqlite
      .prepare("SELECT source FROM registered_providers WHERE id = ?")
      .get(providerId) as { source: string } | undefined;
    if (row === undefined || row.source === "builtin") {
      return false;
    }
    sqlite
      .prepare("DELETE FROM registered_providers WHERE id = ?")
      .run(providerId);
    return true;
  },

  listRegisteredProviders: () =>
    (
      sqlite
        .prepare(
          `SELECT * FROM registered_providers
           ORDER BY source = 'builtin' DESC, created_at ASC, id ASC`
        )
        .all() as unknown as RegisteredProviderRow[]
    ).map(toProviderSpec),

  upsertRegisteredProvider: (spec) => {
    const now = nowIso();
    sqlite
      .prepare(
        `INSERT INTO registered_providers (
           id, label, source, registry_agent_id, command, args_json,
           dialect_id, verified, installable, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
           label = excluded.label,
           source = excluded.source,
           registry_agent_id = excluded.registry_agent_id,
           command = excluded.command,
           args_json = excluded.args_json,
           dialect_id = excluded.dialect_id,
           verified = excluded.verified,
           installable = excluded.installable,
           updated_at = excluded.updated_at`
      )
      .run(
        spec.id,
        spec.label,
        spec.source,
        spec.registryAgentId ?? null,
        spec.command,
        JSON.stringify(spec.args),
        spec.dialectId,
        spec.verified ? 1 : 0,
        spec.installable ? 1 : 0,
        now,
        now
      );
  },
});

export const createProfileStore = (sqlite: DatabaseSync): ProfileStore => {
  const selectProfile = (profileId: string): ProfileDto | null => {
    const row = sqlite
      .prepare("SELECT * FROM profiles WHERE id = ?")
      .get(profileId) as ProfileRow | undefined;
    return row === undefined ? null : toProfileDto(row);
  };

  const readActiveProfileId = (): string => {
    const row = sqlite
      .prepare("SELECT value FROM app_settings WHERE key = ?")
      .get("active_profile_id") as { value: string } | undefined;
    const parsed = row === undefined ? null : parseJson(row.value);
    return typeof parsed === "string" && parsed.length > 0
      ? parsed
      : DEFAULT_PROFILE_ID;
  };

  const writeActiveProfileId = (profileId: string): void => {
    sqlite
      .prepare(
        `INSERT INTO app_settings (key, value, updated_at) VALUES ('active_profile_id', ?, ?)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at`
      )
      .run(JSON.stringify(profileId), nowIso());
  };

  const allocateProfileId = (base: string): string => {
    const slug =
      base
        .toLowerCase()
        .replace(/[^a-z0-9]+/gu, "-")
        .replace(/^-+|-+$/gu, "")
        .slice(0, 48) || "profile";
    let candidate = slug;
    let suffix = 1;
    while (selectProfile(candidate) !== null) {
      suffix += 1;
      candidate = `${slug}-${suffix}`;
    }
    return candidate;
  };

  const upsertHarnessSettings = (
    harnessId: string,
    column: "binary_path" | "catalog_json",
    value: string | null
  ): void => {
    sqlite
      .prepare(
        `INSERT INTO harness_settings (harness_id, ${column}, updated_at) VALUES (?, ?, ?)
         ON CONFLICT(harness_id) DO UPDATE SET ${column} = excluded.${column}, updated_at = excluded.updated_at`
      )
      .run(harnessId, value, nowIso());
  };

  return {
    ...createRegisteredProviderStore(sqlite),

    createProfile: (input) => {
      const id = allocateProfileId(input.name);
      const now = nowIso();
      sqlite
        .prepare(
          "INSERT INTO profiles (id, name, is_builtin, roles_json, created_at, updated_at) VALUES (?, ?, ?, ?, ?, ?)"
        )
        .run(
          id,
          input.name.trim().length > 0 ? input.name.trim() : "Profile",
          input.isBuiltin === true ? 1 : 0,
          JSON.stringify(input.roles),
          now,
          now
        );
      return selectProfile(id) as ProfileDto;
    },

    deleteProfile: (profileId) => {
      if (selectProfile(profileId) === null) {
        return false;
      }
      sqlite.prepare("DELETE FROM profiles WHERE id = ?").run(profileId);
      // The active pointer never dangles: fall back to the first remaining
      // Profile, or drop the setting so `getActiveProfile` seeds itself.
      if (readActiveProfileId() === profileId) {
        const next = sqlite
          .prepare(`SELECT id FROM profiles ${PROFILE_ORDER} LIMIT 1`)
          .get() as { id: string } | undefined;
        if (next === undefined) {
          sqlite
            .prepare("DELETE FROM app_settings WHERE key = ?")
            .run("active_profile_id");
        } else {
          writeActiveProfileId(next.id);
        }
      }
      return true;
    },

    getActiveProfile: () => {
      const active = selectProfile(readActiveProfileId());
      if (active !== null) {
        return active;
      }
      const fallback = sqlite
        .prepare(`SELECT * FROM profiles ${PROFILE_ORDER} LIMIT 1`)
        .get() as ProfileRow | undefined;
      return fallback === undefined ? null : toProfileDto(fallback);
    },

    getProfile: selectProfile,

    getWorkspaceOverridesProfile: (workspaceId) => {
      const row = sqlite
        .prepare("SELECT overrides_profile FROM workspaces WHERE id = ?")
        .get(workspaceId) as { overrides_profile: number } | undefined;
      return row?.overrides_profile === 1;
    },

    harnessSettings: () =>
      (
        sqlite
          .prepare(
            "SELECT harness_id, binary_path, catalog_json, updated_at FROM harness_settings"
          )
          .all() as unknown as {
          harness_id: string;
          binary_path: string | null;
          catalog_json: string | null;
          updated_at: string;
        }[]
      ).map((row) => ({
        binaryPath: row.binary_path,
        configOptions: normalizeConfigOptions(parseJson(row.catalog_json)),
        harnessId: row.harness_id,
        updatedAt: row.updated_at,
      })),

    listProfiles: () =>
      (
        sqlite
          .prepare(`SELECT * FROM profiles ${PROFILE_ORDER}`)
          .all() as unknown as ProfileRow[]
      ).map(toProfileDto),

    setActiveProfileId: (profileId) => {
      if (selectProfile(profileId) === null) {
        return false;
      }
      writeActiveProfileId(profileId);
      return true;
    },

    setHarnessBinaryPath: (input) => {
      upsertHarnessSettings(input.harnessId, "binary_path", input.binaryPath);
    },

    setHarnessCatalog: (input) => {
      upsertHarnessSettings(
        input.harnessId,
        "catalog_json",
        JSON.stringify(input.configOptions)
      );
    },

    setWorkspaceOverridesProfile: (input) => {
      sqlite
        .prepare(
          "UPDATE workspaces SET overrides_profile = ?, updated_at = ? WHERE id = ?"
        )
        .run(input.overrides ? 1 : 0, nowIso(), input.workspaceId);
    },

    setWorkspaceRoleConfig: (input) => {
      const assignments = [
        "model_id = ?",
        "thinking_level = ?",
        "updated_at = ?",
      ];
      const values: (string | null)[] = [
        input.modelId,
        input.thinkingLevel,
        nowIso(),
      ];
      if (input.harnessId !== null) {
        assignments.unshift("harness_id = ?");
        values.unshift(input.harnessId);
      }
      sqlite
        .prepare(`UPDATE workspaces SET ${assignments.join(", ")} WHERE id = ?`)
        .run(...values, input.workspaceId);
    },

    updateProfile: (input) => {
      if (selectProfile(input.profileId) === null) {
        return null;
      }
      const assignments: string[] = ["updated_at = ?"];
      const values: (string | null)[] = [nowIso()];
      if (input.name !== undefined) {
        assignments.unshift("name = ?");
        values.unshift(input.name.trim());
      }
      if (input.roles !== undefined) {
        assignments.unshift("roles_json = ?");
        values.unshift(JSON.stringify(input.roles));
      }
      sqlite
        .prepare(`UPDATE profiles SET ${assignments.join(", ")} WHERE id = ?`)
        .run(...values, input.profileId);
      return selectProfile(input.profileId);
    },
  };
};
