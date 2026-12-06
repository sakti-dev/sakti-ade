import type {
  ConfigOptionChoiceDto,
  HarnessAvailabilityDto,
  ProfileDto,
  ProfileRoleConfig,
  ProfileRoleId,
  ProfileRoles,
} from "@sakti-code/server";
import { createSignal, flush } from "solid-js";

import {
  createProfileRequest,
  deleteProfileRequest,
  discoverHarnessModels,
  fetchHarnesses,
  fetchProfiles,
  setActiveProfileRequest,
  setHarnessBinaryPathRequest,
  updateProfileRequest,
} from "~/shared/lib/server-api";

/**
 * Per-role agent **Profiles** (Ticket 06): SQLite-persisted named presets that
 * assign `(harnessId, modelId, thinkingLevel)` to the four workspace roles,
 * plus the cached model/thinking catalogs the role pickers render.
 */

export const PROFILE_ROLE_IDS: readonly ProfileRoleId[] = [
  "plan",
  "specify",
  "build",
  "review",
];

export const PROFILE_ROLE_LABELS: Record<ProfileRoleId, string> = {
  plan: "Plan",
  specify: "Specify",
  build: "Build",
  review: "Adversarial Review",
};

/** Shown whenever a role has no discovered catalog for its harness yet. */
export const HARNESS_DEFAULT_LABEL = "Harness default";

const DEFAULT_ROLE: ProfileRoleConfig = {
  harnessId: "vibe-acp",
  modelId: null,
  thinkingLevel: null,
};

/** Fresh role matrix for a new Profile (every role on the default harness). */
export const defaultProfileRoles = (): ProfileRoles => ({
  build: { ...DEFAULT_ROLE },
  plan: { ...DEFAULT_ROLE },
  review: { ...DEFAULT_ROLE },
  specify: { ...DEFAULT_ROLE },
});

/** Resolves one role, letting an unset `specify` inherit `plan`. */
export const roleConfigOf = (
  roles: ProfileRoles,
  roleId: ProfileRoleId
): ProfileRoleConfig =>
  roleId === "specify" ? (roles.specify ?? roles.plan) : roles[roleId];

// Profiles are server-synced (SQLite); the store starts with the seeded
// fallback id so the composer chip renders before the first HTTP read lands.
const [profiles, setProfiles] = createSignal<readonly ProfileDto[]>([]);
const [activeProfileId, setActiveProfileId] = createSignal<string>("balanced");
const [harnessCatalog, setHarnessCatalog] = createSignal<
  readonly HarnessAvailabilityDto[]
>([]);

export { activeProfileId, harnessCatalog, profiles, setActiveProfileId };

const profileList = (): readonly ProfileDto[] => profiles() ?? [];

const activeProfile = (): ProfileDto | undefined =>
  profileList().find((profile) => profile.id === activeProfileId());

const profileById = (profileId: string): ProfileDto | undefined =>
  profileList().find((profile) => profile.id === profileId);

/** Reloads Profiles + the active Profile (best-effort). */
export const refreshProfiles = async (): Promise<void> => {
  const result = await fetchProfiles();
  if (result === null || !Array.isArray(result.profiles)) {
    return;
  }
  flush(() => {
    setProfiles(result.profiles);
    setActiveProfileId(result.activeProfileId);
  });
};

/** Reloads harness availability plus the cached catalogs. */
export const refreshHarnessCatalog = async (): Promise<void> => {
  const catalog = await fetchHarnesses();
  if (catalog === null || !Array.isArray(catalog)) {
    return;
  }
  flush(() => {
    setHarnessCatalog(catalog);
  });
};

export const selectActiveProfile = async (profileId: string): Promise<void> => {
  const applied = await setActiveProfileRequest(profileId);
  flush(() => {
    if (applied === null) {
      setActiveProfileId(profileId);
      return;
    }
    setProfiles(applied.profiles);
    setActiveProfileId(applied.activeProfileId);
  });
};

export const createProfile = async (
  name: string,
  roles: ProfileRoles = defaultProfileRoles()
): Promise<ProfileDto | null> => {
  const created = await createProfileRequest({ name, roles });
  if (created === null) {
    return null;
  }
  await refreshProfiles();
  return created;
};

/** Duplicates a Profile under a new name (id is derived server-side). */
export const duplicateProfile = async (
  profileId: string
): Promise<ProfileDto | null> => {
  const source = profileById(profileId);
  if (source === undefined) {
    return null;
  }
  return createProfile(`${source.name} copy`, source.roles);
};

export const deleteProfile = async (profileId: string): Promise<void> => {
  const deleted = await deleteProfileRequest(profileId);
  if (!deleted) {
    return;
  }
  await refreshProfiles();
};

export const renameProfile = async (
  profileId: string,
  name: string
): Promise<void> => {
  const updated = await updateProfileRequest(profileId, { name });
  if (updated === null) {
    return;
  }
  await refreshProfiles();
};

/** Persists one role slot of a Profile (`specify` null = inherit `plan`). */
export const updateProfileRole = async (
  profileId: string,
  roleId: ProfileRoleId,
  config: ProfileRoleConfig | null
): Promise<void> => {
  const profile = profileById(profileId);
  if (profile === undefined) {
    return;
  }
  const roles: ProfileRoles = { ...profile.roles, [roleId]: config };
  const updated = await updateProfileRequest(profileId, { roles });
  if (updated === null) {
    return;
  }
  flush(() => {
    setProfiles((prev) =>
      prev.map((item) => (item.id === updated.id ? updated : item))
    );
  });
  await refreshProfiles();
};

/** **Refresh Models**: discovers one harness's live catalog and caches it. */
export const refreshModels = async (harnessId: string): Promise<void> => {
  const discovered = await discoverHarnessModels(harnessId);
  if (discovered === null) {
    return;
  }
  flush(() => {
    setHarnessCatalog((prev) =>
      prev.map((entry) =>
        entry.id === harnessId ? { ...entry, configOptions: discovered } : entry
      )
    );
  });
};

export const saveBinaryPath = async (
  harnessId: string,
  binaryPath: string | null
): Promise<void> => {
  const updated = await setHarnessBinaryPathRequest(harnessId, binaryPath);
  if (updated === null) {
    return;
  }
  flush(() => {
    setHarnessCatalog(updated);
  });
};

/** Cached `configOptions` for one harness (empty until it is probed). */
export const harnessConfigOptions = (harnessId: string) =>
  harnessCatalog().find((entry) => entry.id === harnessId)?.configOptions ?? [];

/** Discovered model choices for a harness, empty before discovery. */
export const modelChoices = (
  harnessId: string
): readonly ConfigOptionChoiceDto[] =>
  harnessCatalog()
    .find((entry) => entry.id === harnessId)
    ?.configOptions.find((option) => option.id === "model")?.options ?? [];

/**
 * Thinking levels valid for one harness/model pair: the model's
 * `_meta.thinking_levels` when present, otherwise every thinking choice.
 */
export const thinkingChoices = (
  harnessId: string,
  modelId: string | null
): readonly string[] => {
  const options = harnessConfigOptions(harnessId);
  const models = options.find((option) => option.id === "model")?.options ?? [];
  const perModel = models.find((choice) => choice.value === modelId)?.meta
    ?.thinkingLevels;
  if (perModel !== undefined) {
    return perModel;
  }
  const thinkingOption = options.find(
    (option) => option.id === "thinking" || option.id === "thought_level"
  );
  return (thinkingOption?.options ?? []).map((choice) => choice.name);
};

export { activeProfile, profileById, profileList };
