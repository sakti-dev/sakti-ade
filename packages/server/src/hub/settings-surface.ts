import { Context, Effect } from "effect";
import type { ChildProcessSpawner } from "effect/process";

import type { AcpHarnessId } from "../harness/acp-dialect.ts";
import { discoverHarnessConfigOptions } from "../harness/harness-discovery.ts";
import type { HarnessRegistry } from "../harness/harness-registry.ts";
import type { HistoryStore } from "../history/history-store.ts";
import type {
  ConfigOptionDto,
  HarnessAvailabilityDto,
  ProfileRoleId,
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
}

export interface SettingsSurface {
  readonly harnessAvailability: () => Effect.Effect<
    readonly HarnessAvailabilityDto[]
  >;
  readonly settingsProfiles: () => Effect.Effect<SettingsProfilesDto>;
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
}

export const createSettingsSurface = (
  deps: SettingsSurfaceDeps
): SettingsSurface => {
  const { applyRoleConfig, harnessIdFor, harnesses, historyStore } = deps;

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
    settingsProfiles,
    setHarnessBinaryPath,
  };
};
