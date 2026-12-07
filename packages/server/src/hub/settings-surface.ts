import { Context, Effect } from "effect";
import type { ChildProcessSpawner } from "effect/process";

import { withConfigValue } from "../harness/acp-config-options.ts";
import type { AcpHarnessId } from "../harness/acp-dialect.ts";
import {
  makeNoopHarnessInstaller,
  type HarnessInstaller,
  type ManagedInstallStatus,
  type RegisteredProviderSpec,
} from "../harness/harness-contracts.ts";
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
  HarnessInstallUpdatedEvent,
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
  /**
   * Managed ACP provider installer (registry search, install/uninstall);
   * defaults to a no-op installer when omitted.
   */
  readonly installer?: HarnessInstaller | undefined;
  /** Broadcasts `harness.install.updated` progress to every WS client. */
  readonly broadcastInstallUpdated?:
    | ((event: HarnessInstallUpdatedEvent) => Effect.Effect<void>)
    | undefined;
  /**
   * Re-provides the hub's captured child process spawner so install-time
   * catalog discovery can run without a service requirement.
   */
  readonly withSpawner?:
    | (<A, E>(
        effect: Effect.Effect<A, E, ChildProcessSpawner.ChildProcessSpawner>
      ) => Effect.Effect<A, E>)
    | undefined;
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

/** Managed install state fields the installer reports for one harness. */
const managedInstallFields = (
  harnessId: string,
  installer: HarnessInstaller
): {
  readonly installError: string | null;
  readonly installState: ManagedInstallStatus["installState"];
  readonly managedBinaryPath: string | null;
  readonly managedVersion: string | null;
} => {
  const status = installer.getManagedStatus(harnessId);
  return {
    installError: status.installError,
    installState: status.installState,
    managedBinaryPath: status.managedBinaryPath,
    managedVersion: status.managedVersion,
  };
};

/**
 * Overlays registered-provider metadata and managed install state onto the
 * registry availability entries, then appends synthetic entries for
 * providers the registry cannot launch yet (custom/registry entries the
 * compatibility engine has not adopted) so the Providers UI can still list,
 * install, and remove them.
 */
const mergeProviderAvailability = (
  registryEntries: readonly HarnessAvailabilityDto[],
  providers: readonly RegisteredProviderSpec[],
  cachedByHarness: ReadonlyMap<
    string,
    {
      readonly binaryPath: string | null;
      readonly configOptions: readonly ConfigOptionDto[];
    }
  >,
  installer: HarnessInstaller
): readonly HarnessAvailabilityDto[] => {
  const providerById = new Map(
    providers.map((provider) => [provider.id, provider])
  );
  const entries = registryEntries.map((entry) => {
    const cached = cachedByHarness.get(entry.id);
    const provider = providerById.get(entry.id);
    return {
      ...entry,
      binaryPathOverride: cached?.binaryPath ?? null,
      configOptions: cached?.configOptions ?? [],
      // Registration metadata (source/verified/installable), filled only
      // when the registry did not supply it itself.
      ...(provider === undefined || entry.source !== undefined
        ? {}
        : {
            installable: provider.installable,
            source: provider.source,
            verified: provider.verified,
          }),
      ...(entry.installState === undefined
        ? managedInstallFields(entry.id, installer)
        : {}),
    };
  });
  const known = new Set(entries.map((entry) => entry.id));
  const extras = providers
    .filter((provider) => !known.has(provider.id))
    .map((provider) => {
      const cached = cachedByHarness.get(provider.id);
      return {
        ...managedInstallFields(provider.id, installer),
        available: false,
        binaryPath: installer.getManagedBinaryPath(provider.id),
        binaryPathOverride: cached?.binaryPath ?? null,
        command: [provider.command, ...provider.args].join(" "),
        configOptions: cached?.configOptions ?? [],
        id: provider.id,
        installable: provider.installable,
        label: provider.label,
        promptSteers: false,
        signInRequired: false,
        source: provider.source,
        verified: provider.verified,
      };
    });
  return [...entries, ...extras];
};

/**
 * Registered-provider registration Settings surface (migration 11): registry
 * search plus custom/registry registration and removal. Split out of
 * `createSettingsSurface` so the surface body stays a wiring shell,
 * mirroring `createProfileMutations`.
 */
const createProviderRegistration = (
  deps: SettingsSurfaceDeps,
  shared: {
    readonly harnessAvailability: () => Effect.Effect<
      readonly HarnessAvailabilityDto[]
    >;
    readonly installer: HarnessInstaller;
  }
): Pick<
  SettingsSurface,
  "listRegistryHarnesses" | "registerHarness" | "unregisterHarness"
> => {
  const { harnesses, historyStore } = deps;
  const { harnessAvailability, installer } = shared;

  /** Re-reads the providers table and pushes it into the registry. */
  const refreshRegisteredProviders = (): Effect.Effect<void> =>
    Effect.gen(function* () {
      const providers = yield* Effect.orDie(
        historyStore.listRegisteredProviders()
      );
      harnesses.refreshRegisteredProviders?.(providers);
    });

  /** Failed provider mutation: the error plus the unchanged availability. */
  const providerError = (
    error: string
  ): Effect.Effect<{
    readonly harnesses: readonly HarnessAvailabilityDto[];
    readonly error: string;
  }> =>
    Effect.gen(function* () {
      const current = yield* harnessAvailability();
      return { error, harnesses: current };
    });

  /** Launch command for one registry agent's distribution channel. */
  const commandForAgent = (
    agent: AcpRegistryAgentDto
  ): { readonly args: readonly string[]; readonly command: string } => {
    switch (agent.distribution) {
      case "npx":
      case "uvx":
        return { args: [agent.id], command: agent.distribution };
      default:
        return { args: [], command: agent.id };
    }
  };

  const listRegistryHarnesses = (
    query?: string | undefined
  ): Effect.Effect<readonly AcpRegistryAgentDto[]> =>
    Effect.gen(function* () {
      const providers = yield* Effect.orDie(
        historyStore.listRegisteredProviders()
      );
      return yield* installer.searchRegistry(
        query,
        new Set(providers.map((provider) => provider.id))
      );
    });

  const registerHarness = (
    input: RegisterHarnessInput
  ): Effect.Effect<{
    readonly harnesses: readonly HarnessAvailabilityDto[];
    readonly error?: string | undefined;
  }> =>
    Effect.gen(function* () {
      const trimmed = (value: string | undefined): string =>
        value === undefined ? "" : value.trim();
      let spec: RegisteredProviderSpec;
      if (input.source === "registry") {
        const agentId = trimmed(input.registryAgentId);
        if (agentId.length === 0) {
          return yield* providerError("registryAgentId is required");
        }
        const agent = yield* installer.getRegistryAgent(agentId);
        if (agent === null) {
          return yield* providerError(`unknown registry agent: ${agentId}`);
        }
        const command = commandForAgent(agent);
        spec = {
          args: command.args,
          command: command.command,
          dialectId: "vibe-acp",
          id: agent.id,
          installable: true,
          label: agent.name,
          registryAgentId: agent.id,
          source: "registry",
          verified: agent.verified,
        };
      } else {
        const id = trimmed(input.id);
        const label = trimmed(input.label);
        const command = trimmed(input.command);
        if (id.length === 0 || label.length === 0 || command.length === 0) {
          return yield* providerError(
            "a custom harness needs a non-empty id, label, and command"
          );
        }
        const dialectId = trimmed(input.dialectId);
        spec = {
          args: input.args ?? [],
          command,
          dialectId: dialectId.length > 0 ? dialectId : "vibe-acp",
          id,
          installable: false,
          label,
          registryAgentId: null,
          source: "custom",
          verified: false,
        };
      }
      const providers = yield* Effect.orDie(
        historyStore.listRegisteredProviders()
      );
      const builtin = providers.some(
        (provider) => provider.source === "builtin" && provider.id === spec.id
      );
      if (builtin) {
        return yield* providerError(
          `built-in harnesses cannot be re-registered: ${spec.id}`
        );
      }
      yield* Effect.orDie(historyStore.upsertRegisteredProvider(spec));
      yield* refreshRegisteredProviders();
      return { harnesses: yield* harnessAvailability() };
    });

  const unregisterHarness = (
    harnessId: string
  ): Effect.Effect<{
    readonly ok: boolean;
    readonly harnesses: readonly HarnessAvailabilityDto[];
    readonly error?: string | undefined;
  }> =>
    Effect.gen(function* () {
      const providers = yield* Effect.orDie(
        historyStore.listRegisteredProviders()
      );
      const provider = providers.find((entry) => entry.id === harnessId);
      const refuse = (error: string) =>
        Effect.gen(function* () {
          const failed = yield* providerError(error);
          return { ...failed, ok: false };
        });
      if (provider === undefined) {
        return yield* refuse(`unknown harness: ${harnessId}`);
      }
      if (provider.source === "builtin") {
        return yield* refuse("built-in harnesses cannot be unregistered");
      }
      // A harness with a live turn stays registered: removing it would cut
      // the workspace's ACP subprocess out from under the streaming turn.
      const projects = yield* Effect.orDie(historyStore.listProjects());
      for (const project of projects) {
        for (const workspace of project.workspaces) {
          if (
            workspace.status !== "archived" &&
            deps.hasActiveTurn(workspace.id) &&
            deps.harnessIdFor(workspace.id) === harnessId
          ) {
            return yield* refuse(
              `workspace ${workspace.name} has an active turn on ${harnessId}`
            );
          }
        }
      }
      const deleted = yield* Effect.orDie(
        historyStore.deleteRegisteredProvider(harnessId)
      );
      if (!deleted) {
        return yield* refuse(`unknown harness: ${harnessId}`);
      }
      yield* refreshRegisteredProviders();
      return { harnesses: yield* harnessAvailability(), ok: true };
    });

  return {
    listRegistryHarnesses,
    registerHarness,
    unregisterHarness,
  };
};

/**
 * Registered-provider install Settings surface (migration 11): managed
 * install/uninstall with `harness.install.updated` progress broadcasts, and
 * launch verification.
 */
const createProviderInstall = (
  deps: SettingsSurfaceDeps,
  shared: {
    readonly harnessAvailability: () => Effect.Effect<
      readonly HarnessAvailabilityDto[]
    >;
    readonly discoverHarness: (
      harnessId: string
    ) => Effect.Effect<
      readonly ConfigOptionDto[],
      never,
      ChildProcessSpawner.ChildProcessSpawner
    >;
    readonly installer: HarnessInstaller;
  }
): Pick<
  SettingsSurface,
  "installHarness" | "uninstallHarness" | "verifyHarness"
> => {
  const { harnesses, historyStore } = deps;
  const { discoverHarness, harnessAvailability, installer } = shared;

  const broadcastInstall = (
    event: HarnessInstallUpdatedEvent
  ): Effect.Effect<void> =>
    deps.broadcastInstallUpdated === undefined
      ? Effect.void
      : deps.broadcastInstallUpdated(event);

  const installHarness = (
    harnessId: string
  ): Effect.Effect<readonly HarnessAvailabilityDto[]> =>
    Effect.gen(function* () {
      const providers = yield* Effect.orDie(
        historyStore.listRegisteredProviders()
      );
      const spec = providers.find((entry) => entry.id === harnessId);
      if (spec === undefined) {
        return yield* harnessAvailability();
      }
      yield* broadcastInstall({
        harnessId,
        installState: "installing",
        type: "harness.install.updated",
      });
      const result = yield* installer.install(spec, (progress) => {
        // The installer callback is synchronous, so progress rides the WS
        // broadcast fire-and-forget instead of blocking the install RPC.
        void Effect.runPromise(
          broadcastInstall({
            harnessId: progress.harnessId,
            installState: progress.installState,
            ...(progress.managedVersion === undefined
              ? {}
              : { managedVersion: progress.managedVersion }),
            ...(progress.error === undefined ? {} : { error: progress.error }),
            type: "harness.install.updated",
          })
        ).catch(() => {});
      });
      harnesses.refreshManagedInstalls?.();
      if (result.ok) {
        yield* broadcastInstall({
          harnessId,
          installState: result.status.installState,
          managedVersion: result.status.managedVersion,
          type: "harness.install.updated",
        });
        // A freshly installed harness starts with an empty cached catalog;
        // discover the initial one right away when the registry can launch it.
        const stored = yield* Effect.orDie(historyStore.harnessSettings());
        const cached = stored.find((entry) => entry.harnessId === harnessId);
        if (
          (cached?.configOptions.length ?? 0) === 0 &&
          deps.withSpawner !== undefined &&
          harnesses.ids.includes(harnessId as AcpHarnessId)
        ) {
          yield* deps.withSpawner(discoverHarness(harnessId));
        }
      } else {
        yield* broadcastInstall({
          harnessId,
          installState: result.status.installState,
          error: result.error ?? result.status.installError ?? "install failed",
          type: "harness.install.updated",
        });
      }
      return yield* harnessAvailability();
    });

  const uninstallHarness = (
    harnessId: string
  ): Effect.Effect<readonly HarnessAvailabilityDto[]> =>
    Effect.gen(function* () {
      const status = yield* installer.uninstall(harnessId);
      harnesses.refreshManagedInstalls?.();
      yield* broadcastInstall({
        harnessId,
        installState: status.installState,
        type: "harness.install.updated",
      });
      return yield* harnessAvailability();
    });

  const verifyHarness = (
    harnessId: string
  ): Effect.Effect<HarnessVerifyResultDto> =>
    Effect.gen(function* () {
      if (harnesses.verify !== undefined) {
        return harnesses.verify(harnessId);
      }
      // Fallback: resolve the launch spec and report the candidate that would
      // actually spawn; a user binary override is surfaced as `override`.
      const launched = harnesses.launch({
        harnessId,
        permissionMode: "ask",
      });
      const stored = yield* Effect.orDie(historyStore.harnessSettings());
      const override =
        stored.find((entry) => entry.harnessId === harnessId)?.binaryPath ??
        null;
      let activeSource: HarnessVerifyResultDto["activeSource"] = null;
      if (override !== null) {
        activeSource = "override";
      } else if (launched.binaryPath !== null) {
        activeSource = "path";
      }
      return {
        activeSource,
        binaryPath: launched.binaryPath,
        detectedVersion: null,
        harnessId,
        ok: launched.unavailableReason === undefined,
        ...(launched.unavailableReason === undefined
          ? {}
          : { reason: launched.unavailableReason }),
        skippedCandidates: [],
      };
    });

  return {
    installHarness,
    uninstallHarness,
    verifyHarness,
  };
};

export const createSettingsSurface = (
  deps: SettingsSurfaceDeps
): SettingsSurface => {
  const { applyRoleConfig, harnesses, historyStore } = deps;
  const installer = deps.installer ?? makeNoopHarnessInstaller();

  /** Registry availability merged with cached catalogs + overrides. */
  const harnessAvailability = (): Effect.Effect<
    readonly HarnessAvailabilityDto[]
  > =>
    Effect.gen(function* () {
      const stored = yield* Effect.orDie(historyStore.harnessSettings());
      const cachedByHarness = new Map(
        stored.map((entry) => [
          entry.harnessId,
          { binaryPath: entry.binaryPath, configOptions: entry.configOptions },
        ])
      );
      const providers = yield* Effect.orDie(
        historyStore.listRegisteredProviders()
      );
      return mergeProviderAvailability(
        harnesses.availability(),
        providers,
        cachedByHarness,
        installer
      );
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
    ...createProviderRegistration(deps, {
      harnessAvailability,
      installer,
    }),
    ...createProviderInstall(deps, {
      discoverHarness,
      harnessAvailability,
      installer,
    }),
    setHarnessBinaryPath,
    settingsProfiles,
    ...createProfileMutations(deps),
  };
};
