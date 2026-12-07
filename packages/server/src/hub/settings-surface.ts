import { Context, Effect } from "effect";
import type { ChildProcessSpawner } from "effect/process";

import { withConfigValue } from "../harness/acp-config-options.ts";
import type { AcpHarnessId } from "../harness/acp-dialect.ts";
import { discoverHarnessConfigOptions } from "../harness/harness-discovery.ts";
import type { HarnessRegistry } from "../harness/harness-registry.ts";
import type { HistoryStore } from "../history/history-store.ts";
import {
  resolveProfileRole,
  roleForWorkspace,
} from "../profiles/profile-roles.ts";
import type {
  AcpRegistryAgentDto,
  ConfigOptionDto,
  HarnessAvailabilityDto,
  HarnessVerifyResultDto,
  ProfileDto,
  ProfileRoleId,
  ProfileRoles,
  RegisterHarnessInput,
  SettingsProfilesDto,
} from "../protocol.ts";

/**
 * The `#/settings` HTTP surface (Ticket 06): Profile CRUD reads, the active
 * Profile, per-harness binary overrides, **Refresh Models** discovery, and the
 * Plan-role bootstrap for a fresh workspace. Split out of `ChatHub.layer` so
 * the hub body stays a wiring shell.
 */

export interface SettingsSurfaceDeps {
  readonly historyStore: Context.Service.Shape<typeof HistoryStore>;
  readonly harnesses: HarnessRegistry;
  readonly harnessIdFor: (workspaceId: string) => AcpHarnessId;
  /** Applies one Profile role to a workspace; false when no Profile exists. */
  readonly applyRoleConfig: (
    workspaceId: string,
    roleId: ProfileRoleId
  ) => Effect.Effect<boolean>;
  readonly emitWorkspaceConfigSnapshot: (
    workspaceId: string
  ) => Effect.Effect<void>;
  readonly overridesProfileFor: (workspaceId: string) => Effect.Effect<boolean>;
  readonly hasActiveTurn: (workspaceId: string) => boolean;
  readonly stageProfileSync: (workspaceId: string) => void;
}

export interface SettingsSurface {
  readonly harnessAvailability: () => Effect.Effect<
    readonly HarnessAvailabilityDto[]
  >;
  readonly settingsProfiles: () => Effect.Effect<SettingsProfilesDto>;
  readonly updateProfile: (input: {
    readonly profileId: string;
    readonly name?: string | undefined;
    readonly roles?: ProfileRoles | undefined;
  }) => Effect.Effect<ProfileDto | null>;
  readonly deleteProfile: (profileId: string) => Effect.Effect<boolean>;
  readonly setActiveProfile: (profileId: string) => Effect.Effect<boolean>;
  readonly setHarnessBinaryPath: (
    harnessId: string,
    binaryPath: string | null
  ) => Effect.Effect<readonly HarnessAvailabilityDto[]>;
  readonly discoverHarness: (
    harnessId: string
  ) => Effect.Effect<
    readonly ConfigOptionDto[],
    never,
    ChildProcessSpawner.ChildProcessSpawner
  >;
  readonly applyPlanProfileDefaults: (
    workspaceId: string
  ) => Effect.Effect<void>;
  readonly syncWorkspaceToActiveProfile: (
    workspaceId: string
  ) => Effect.Effect<void>;
  readonly listRegistryHarnesses: (
    query?: string | undefined
  ) => Effect.Effect<readonly AcpRegistryAgentDto[]>;
  readonly registerHarness: (input: RegisterHarnessInput) => Effect.Effect<{
    readonly harnesses: readonly HarnessAvailabilityDto[];
    readonly error?: string | undefined;
  }>;
  readonly unregisterHarness: (harnessId: string) => Effect.Effect<{
    readonly ok: boolean;
    readonly harnesses: readonly HarnessAvailabilityDto[];
    readonly error?: string | undefined;
  }>;
  readonly installHarness: (
    harnessId: string
  ) => Effect.Effect<readonly HarnessAvailabilityDto[]>;
  readonly uninstallHarness: (
    harnessId: string
  ) => Effect.Effect<readonly HarnessAvailabilityDto[]>;
  readonly verifyHarness: (
    harnessId: string
  ) => Effect.Effect<HarnessVerifyResultDto>;
}

/** Resolves cached `configOptions` for a harness overlaid with saved prefs. */
export const cachedOptionsForHarness = (
  historyStore: Context.Service.Shape<typeof HistoryStore>,
  harnessId: AcpHarnessId,
  prefs: {
    readonly modelId: string | null;
    readonly thinkingLevel: string | null;
  } | null
): Effect.Effect<readonly ConfigOptionDto[]> =>
  Effect.gen(function* () {
    const storedSettings = yield* Effect.orDie(historyStore.harnessSettings());
    let options =
      storedSettings.find((entry) => entry.harnessId === harnessId)
        ?.configOptions ?? [];
    if (prefs?.modelId != null && options.length > 0) {
      options = withConfigValue(options, "model", prefs.modelId);
    }
    if (prefs?.thinkingLevel != null && options.length > 0) {
      const thinkingOption = options.find(
        (option) => option.id === "thinking" || option.id === "thought_level"
      );
      if (thinkingOption !== undefined) {
        options = withConfigValue(
          options,
          thinkingOption.id,
          prefs.thinkingLevel
        );
      }
    }
    return options;
  });

/**
 * Resolves the initial harness for a workspace whose `harness_id` is still
 * `NULL`, following the active Profile for its role unless pinned.
 */
export const resolveInitialWorkspaceHarness = (input: {
  readonly historyStore: Context.Service.Shape<typeof HistoryStore>;
  readonly harnesses: HarnessRegistry;
  readonly overridesProfileFor: (workspaceId: string) => Effect.Effect<boolean>;
  readonly workspaceId: string;
}): Effect.Effect<AcpHarnessId> =>
  Effect.gen(function* () {
    const { harnesses, historyStore, overridesProfileFor, workspaceId } = input;
    const row = yield* Effect.orDie(historyStore.getWorkspaceRow(workspaceId));
    const overrides = row !== null && (yield* overridesProfileFor(workspaceId));
    if (row === null || overrides) {
      return harnesses.normalize(null);
    }
    const active = yield* Effect.orDie(historyStore.getActiveProfile());
    if (active === null) {
      return harnesses.normalize(null);
    }
    const roleConfig = resolveProfileRole(active.roles, roleForWorkspace(row));
    const harnessId = harnesses.normalize(roleConfig.harnessId);
    yield* Effect.orDie(
      historyStore.setWorkspaceRoleConfig({
        harnessId,
        modelId: roleConfig.modelId,
        thinkingLevel: roleConfig.thinkingLevel,
        workspaceId,
      })
    );
    return harnessId;
  });

const syncSingleWorkspace = (
  deps: Pick<
    SettingsSurfaceDeps,
    | "applyRoleConfig"
    | "emitWorkspaceConfigSnapshot"
    | "hasActiveTurn"
    | "historyStore"
    | "overridesProfileFor"
    | "stageProfileSync"
  >,
  workspaceId: string
): Effect.Effect<void> =>
  Effect.gen(function* () {
    const row = yield* Effect.orDie(
      deps.historyStore.getWorkspaceRow(workspaceId)
    );
    if (
      row === null ||
      row.status === "archived" ||
      (yield* deps.overridesProfileFor(workspaceId))
    ) {
      return;
    }
    if (deps.hasActiveTurn(workspaceId)) {
      deps.stageProfileSync(workspaceId);
      return;
    }
    yield* deps.applyRoleConfig(workspaceId, roleForWorkspace(row));
    yield* deps.emitWorkspaceConfigSnapshot(workspaceId);
  });

const syncFollowingWorkspaces = (
  deps: Pick<
    SettingsSurfaceDeps,
    | "applyRoleConfig"
    | "emitWorkspaceConfigSnapshot"
    | "hasActiveTurn"
    | "historyStore"
    | "overridesProfileFor"
    | "stageProfileSync"
  >
): Effect.Effect<void> =>
  Effect.gen(function* () {
    const projectList = yield* Effect.orDie(deps.historyStore.listProjects());
    for (const project of projectList) {
      for (const workspace of project.workspaces) {
        if (workspace.status !== "archived" && !workspace.overridesProfile) {
          yield* syncSingleWorkspace(deps, workspace.id);
        }
      }
    }
  });

const createProfileMutations = (
  deps: SettingsSurfaceDeps
): Pick<
  SettingsSurface,
  | "deleteProfile"
  | "setActiveProfile"
  | "syncWorkspaceToActiveProfile"
  | "updateProfile"
> => {
  const runSync = (): Effect.Effect<void> => syncFollowingWorkspaces(deps);
  return {
    deleteProfile: (profileId) =>
      Effect.gen(function* () {
        const previousActive = yield* Effect.orDie(
          deps.historyStore.getActiveProfile()
        );
        const deleted = yield* Effect.orDie(
          deps.historyStore.deleteProfile(profileId)
        );
        if (deleted && previousActive?.id === profileId) {
          yield* runSync();
        }
        return deleted;
      }),
    setActiveProfile: (profileId) =>
      Effect.gen(function* () {
        const applied = yield* Effect.orDie(
          deps.historyStore.setActiveProfileId(profileId)
        );
        if (applied) {
          yield* runSync();
        }
        return applied;
      }),
    syncWorkspaceToActiveProfile: (workspaceId) =>
      syncSingleWorkspace(deps, workspaceId),
    updateProfile: (input) =>
      Effect.gen(function* () {
        const updated = yield* Effect.orDie(
          deps.historyStore.updateProfile(input)
        );
        if (
          updated !== null &&
          (yield* Effect.orDie(deps.historyStore.getActiveProfile()))?.id ===
            updated.id
        ) {
          yield* runSync();
        }
        return updated;
      }),
  };
};

export const createSettingsSurface = (
  deps: SettingsSurfaceDeps
): SettingsSurface => {
  const { applyRoleConfig, harnesses, historyStore } = deps;

  /** Registry availability merged with cached catalogs + overrides. */
  const harnessAvailability = (): Effect.Effect<
    readonly HarnessAvailabilityDto[]
  > =>
    Effect.gen(function* () {
      const stored = yield* Effect.orDie(historyStore.harnessSettings());
      const byId = new Map(stored.map((entry) => [entry.harnessId, entry]));
      return harnesses.availability().map((entry) => {
        const cached = byId.get(entry.id);
        return {
          ...entry,
          binaryPathOverride: cached?.binaryPath ?? null,
          configOptions: cached?.configOptions ?? [],
        };
      });
    });

  const settingsProfiles = (): Effect.Effect<SettingsProfilesDto> =>
    Effect.gen(function* () {
      const profiles = yield* Effect.orDie(historyStore.listProfiles());
      const active = yield* Effect.orDie(historyStore.getActiveProfile());
      return { activeProfileId: active?.id ?? "", profiles };
    });

  /** Persists the user's binary override and re-resolves candidates. */
  const setHarnessBinaryPath = (
    harnessId: string,
    binaryPath: string | null
  ): Effect.Effect<readonly HarnessAvailabilityDto[]> =>
    Effect.gen(function* () {
      yield* Effect.orDie(
        historyStore.setHarnessBinaryPath({ binaryPath, harnessId })
      );
      const stored = yield* Effect.orDie(historyStore.harnessSettings());
      const overrides: Partial<Record<AcpHarnessId, string>> = {};
      for (const entry of stored) {
        if (
          entry.binaryPath !== null &&
          harnesses.ids.includes(entry.harnessId as AcpHarnessId)
        ) {
          overrides[entry.harnessId as AcpHarnessId] = entry.binaryPath;
        }
      }
      harnesses.refreshBinaryOverrides(overrides);
      return yield* harnessAvailability();
    });

  /**
   * **Refresh Models**: one isolated `initialize` + `session/new` probe in a
   * throwaway temp dir reads the live catalog, caches it in
   * `harness_settings.catalog_json`, and closes the subprocess.
   */
  const discoverHarness = (
    harnessIdRaw: string
  ): Effect.Effect<
    readonly ConfigOptionDto[],
    never,
    ChildProcessSpawner.ChildProcessSpawner
  > =>
    Effect.gen(function* () {
      if (!harnesses.ids.includes(harnessIdRaw as AcpHarnessId)) {
        return [];
      }
      const harnessId = harnessIdRaw as AcpHarnessId;
      const launched = harnesses.launch({ harnessId, permissionMode: "ask" });
      const catalog = yield* discoverHarnessConfigOptions({
        dialect: launched.dialect,
        harnessId,
        spec: launched.spec,
      });
      if (catalog.length > 0) {
        yield* Effect.orDie(
          historyStore.setHarnessCatalog({ configOptions: catalog, harnessId })
        );
      }
      return catalog;
    });

  /**
   * A brand-new Plan workspace starts on the active Profile's `plan` role;
   * workspaces that already ran a turn keep their own settings.
   */
  const applyPlanProfileDefaults = (workspaceId: string): Effect.Effect<void> =>
    Effect.gen(function* () {
      const row = yield* Effect.orDie(
        historyStore.getWorkspaceRow(workspaceId)
      );
      if (row === null || row.overridesProfile) {
        return;
      }
      const session = yield* Effect.orDie(
        historyStore.getWorkspaceSession(workspaceId)
      );
      if (
        session !== null &&
        (session.harnessId !== null || session.harnessSessionId !== null)
      ) {
        return;
      }
      yield* applyRoleConfig(workspaceId, "plan");
    });

  return {
    applyPlanProfileDefaults,
    discoverHarness,
    harnessAvailability,
    installHarness: () => harnessAvailability(),
    listRegistryHarnesses: () => Effect.succeed([]),
    registerHarness: () =>
      harnessAvailability().pipe(
        Effect.map((harnessesList) => ({ harnesses: harnessesList }))
      ),
    setHarnessBinaryPath,
    settingsProfiles,
    uninstallHarness: () => harnessAvailability(),
    unregisterHarness: () =>
      harnessAvailability().pipe(
        Effect.map((harnessesList) => ({ ok: false, harnesses: harnessesList }))
      ),
    verifyHarness: (harnessId) =>
      Effect.succeed({
        harnessId,
        ok: false,
        activeSource: null,
        binaryPath: null,
        detectedVersion: null,
        reason: "verifyHarness not implemented yet",
        skippedCandidates: [],
      }),
    ...createProfileMutations(deps),
  };
};
