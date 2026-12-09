import type {
  AcpRegistryAgentDto,
  ConfigOptionChoiceDto,
  HarnessAvailabilityDto,
  HarnessVerifyResultDto,
  ProfileDto,
  ProfileRoleConfig,
  ProfileRoleId,
  ProfileRoles,
  RegisterHarnessInput,
} from "@sakti-code/server";
import { createSignal, flush } from "solid-js";

import { onHarnessInstallUpdated } from "~/domains/chat/stores/chat-store";
import {
  createProfileRequest,
  deleteProfileRequest,
  discoverHarnessModels,
  fetchHarnesses,
  fetchProfiles,
  fetchRegistryHarnesses,
  installHarnessRequest,
  registerHarnessRequest,
  setActiveProfileRequest,
  setHarnessBinaryPathRequest,
  uninstallHarnessRequest,
  unregisterHarnessRequest,
  updateProfileRequest,
  verifyHarnessRequest,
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
  "verify",
];

export const PROFILE_ROLE_LABELS: Record<ProfileRoleId, string> = {
  plan: "Plan",
  specify: "Specify",
  build: "Build",
  verify: "Adversarial Review",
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
  verify: { ...DEFAULT_ROLE },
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

// Providers (registered ACP clients): registry browser + managed installs.
const [registryAgents, setRegistryAgents] = createSignal<
  readonly AcpRegistryAgentDto[]
>([]);
const [registryQuery, setRegistryQuery] = createSignal("");
const [registryLoading, setRegistryLoading] = createSignal(false);
/** Last `POST /harnesses/:id/verify` result per provider. */
const [verifyResultsByHarness, setVerifyResultsByHarness] = createSignal<
  Record<string, HarnessVerifyResultDto>
>({});
const [installingHarnesses, setInstallingHarnesses] = createSignal<
  readonly string[]
>([]);
const [verifyingHarnesses, setVerifyingHarnesses] = createSignal<
  readonly string[]
>([]);
const [providerActionError, setProviderActionError] = createSignal<
  string | null
>(null);

export {
  activeProfileId,
  harnessCatalog,
  installingHarnesses,
  profiles,
  providerActionError,
  registryAgents,
  registryLoading,
  registryQuery,
  setActiveProfileId,
  setProviderActionError,
  setRegistryQuery,
  verifyingHarnesses,
  verifyResultsByHarness,
};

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

const withId = (ids: readonly string[], id: string): readonly string[] =>
  ids.includes(id) ? ids : [...ids, id];

const withoutId = (ids: readonly string[], id: string): readonly string[] =>
  ids.filter((item) => item !== id);

/**
 * Live managed-install progress: `harness.install.updated` patches the
 * provider card's `installState` immediately, and a terminal state re-reads
 * `/harnesses` once so the managed binary/version land on the card.
 */
onHarnessInstallUpdated((event) => {
  flush(() => {
    setHarnessCatalog((prev) =>
      prev.map((entry) =>
        entry.id === event.harnessId
          ? {
              ...entry,
              installError: event.error ?? null,
              installState: event.installState,
              ...(event.managedVersion === null ||
              event.managedVersion === undefined
                ? {}
                : { managedVersion: event.managedVersion }),
            }
          : entry
      )
    );
  });
  if (event.installState === "installed" || event.installState === "failed") {
    void refreshHarnessCatalog();
  }
});

/**
 * Loads ACP Registry agents for the Providers browser (`q=` filters
 * server-side; an empty query lists every agent). The synchronous signal
 * writes skip `flush()` so it is safe to call from `onSettled`.
 */
export const loadRegistryAgents = async (query?: string): Promise<void> => {
  if (query !== undefined) {
    setRegistryQuery(query);
  }
  setRegistryLoading(true);
  const agents = await fetchRegistryHarnesses(query);
  flush(() => {
    setRegistryLoading(false);
    if (agents !== null) {
      setRegistryAgents(agents);
    }
  });
};

/** Registers a provider (Registry agent or custom ACP command). */
export const registerProvider = async (
  input: RegisterHarnessInput
): Promise<boolean> => {
  const result = await registerHarnessRequest(input);
  if (result === null) {
    flush(() => {
      setProviderActionError("server unavailable");
    });
    return false;
  }
  flush(() => {
    setProviderActionError(result.error ?? null);
    if (result.harnesses.length > 0) {
      setHarnessCatalog(result.harnesses);
    }
    if (input.source === "registry" && input.registryAgentId !== undefined) {
      const agentId = input.registryAgentId;
      setRegistryAgents((prev) =>
        prev.map((agent) =>
          agent.id === agentId ? { ...agent, registered: true } : agent
        )
      );
    }
  });
  return result.error === undefined;
};

/** Removes a non-builtin provider registration. */
export const unregisterProvider = async (
  harnessId: string
): Promise<boolean> => {
  const result = await unregisterHarnessRequest(harnessId);
  if (result === null) {
    flush(() => {
      setProviderActionError("server unavailable");
    });
    return false;
  }
  flush(() => {
    setProviderActionError(result.error ?? null);
    if (result.harnesses.length > 0) {
      setHarnessCatalog(result.harnesses);
    }
  });
  return result.error === undefined;
};

/** Starts a managed (app-owned) install; progress streams via WS events. */
export const installProvider = async (harnessId: string): Promise<void> => {
  flush(() => {
    setInstallingHarnesses((prev) => withId(prev, harnessId));
  });
  const updated = await installHarnessRequest(harnessId);
  flush(() => {
    setInstallingHarnesses((prev) => withoutId(prev, harnessId));
    if (updated !== null) {
      setHarnessCatalog(updated);
      setProviderActionError(null);
    }
  });
};

/** Removes a managed install (falls back to PATH/override discovery). */
export const uninstallProvider = async (harnessId: string): Promise<void> => {
  flush(() => {
    setInstallingHarnesses((prev) => withId(prev, harnessId));
  });
  const updated = await uninstallHarnessRequest(harnessId);
  flush(() => {
    setInstallingHarnesses((prev) => withoutId(prev, harnessId));
    if (updated !== null) {
      setHarnessCatalog(updated);
      setProviderActionError(null);
    }
  });
};

/** Verifies one provider's connection and caches the per-path result. */
export const verifyProvider = async (harnessId: string): Promise<void> => {
  flush(() => {
    setVerifyingHarnesses((prev) => withId(prev, harnessId));
  });
  const result = await verifyHarnessRequest(harnessId);
  flush(() => {
    setVerifyingHarnesses((prev) => withoutId(prev, harnessId));
    if (result !== null) {
      setVerifyResultsByHarness((prev) => ({ ...prev, [harnessId]: result }));
    }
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
