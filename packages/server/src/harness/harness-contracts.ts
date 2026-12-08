import { Effect } from "effect";

import type {
  AcpRegistryAgentDto,
  HarnessInstallState,
  HarnessSource,
} from "../protocol.ts";

/**
 * Frozen contract types shared between the harness compatibility/installer
 * engine (`harness/*`), persistence/settings surface (`history/*`, `hub/*`,
 * `server/*`), and the Desktop Providers UI.
 */

export interface RegisteredProviderSpec {
  readonly id: string;
  readonly label: string;
  readonly source: HarnessSource;
  readonly registryAgentId?: string | null | undefined;
  readonly command: string;
  readonly args: readonly string[];
  readonly dialectId: string;
  readonly verified: boolean;
  readonly installable: boolean;
}

export interface HarnessCompatibilityVerdict {
  readonly ok: boolean;
  readonly blocked: boolean;
  readonly reason?: string | undefined;
}

export interface HarnessPreflightResult {
  readonly ok: boolean;
  readonly blocked: boolean;
  readonly reason?: string | undefined;
  readonly detectedVersion?: string | null | undefined;
  readonly protocolVersion?: number | undefined;
}

export interface ManagedInstallStatus {
  readonly harnessId: string;
  readonly installable: boolean;
  readonly installState: HarnessInstallState;
  readonly managedVersion: string | null;
  readonly managedBinaryPath: string | null;
  readonly installError: string | null;
}

export interface HarnessInstallProgress {
  readonly harnessId: string;
  readonly installState: HarnessInstallState;
  readonly managedVersion?: string | null | undefined;
  readonly error?: string | undefined;
}

export interface HarnessInstallResult {
  readonly ok: boolean;
  readonly status: ManagedInstallStatus;
  readonly error?: string | undefined;
}

export interface HarnessInstaller {
  readonly searchRegistry: (
    query?: string | undefined,
    registeredIds?: ReadonlySet<string>
  ) => Effect.Effect<readonly AcpRegistryAgentDto[], never>;
  readonly getRegistryAgent: (
    agentId: string
  ) => Effect.Effect<AcpRegistryAgentDto | null, never>;
  readonly getManagedStatus: (harnessId: string) => ManagedInstallStatus;
  readonly getManagedBinaryPath: (harnessId: string) => string | null;
  readonly install: (
    spec: RegisteredProviderSpec,
    onProgress?: ((event: HarnessInstallProgress) => void) | undefined
  ) => Effect.Effect<HarnessInstallResult, never>;
  readonly uninstall: (
    harnessId: string
  ) => Effect.Effect<ManagedInstallStatus, never>;
}

/**
 * Default no-op installer used when managed installs are disabled (e.g. unit
 * tests using script-mode mocks) or before a concrete installer is wired.
 */
export const makeNoopHarnessInstaller = (): HarnessInstaller => ({
  searchRegistry: () => Effect.succeed([]),
  getRegistryAgent: () => Effect.succeed(null),
  getManagedStatus: (harnessId) => ({
    harnessId,
    installable: false,
    installState: "not_applicable",
    managedVersion: null,
    managedBinaryPath: null,
    installError: null,
  }),
  getManagedBinaryPath: () => null,
  install: (spec) =>
    Effect.succeed({
      ok: false,
      status: {
        harnessId: spec.id,
        installable: spec.installable,
        installState: "failed",
        managedVersion: null,
        managedBinaryPath: null,
        installError: "managed installer is not configured",
      },
      error: "managed installer is not configured",
    }),
  uninstall: (harnessId) =>
    Effect.succeed({
      harnessId,
      installable: false,
      installState: "not_installed",
      managedVersion: null,
      managedBinaryPath: null,
      installError: null,
    }),
});
