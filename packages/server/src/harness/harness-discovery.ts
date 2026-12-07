import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { Effect, Exit, Scope } from "effect";
import type { ChildProcessSpawner } from "effect/process";

import type { ConfigOptionDto } from "../protocol.ts";
import { connect, harnessCommand } from "./acp-client.ts";
import type { AcpDialect } from "./acp-dialect.ts";
import type { HarnessLaunchSpec } from "./launch-spec.ts";

/**
 * **Refresh Models** (`POST /harnesses/:id/discover`): opens one ephemeral ACP
 * session in a throwaway temp directory and reads its `configOptions`, so the
 * Settings page can populate real model/thinking catalogs without touching any
 * workspace. The subprocess is closed right after the catalog is read.
 */

export interface DiscoverHarnessInput {
  readonly harnessId: string;
  readonly dialect: AcpDialect;
  readonly spec: HarnessLaunchSpec;
}

const makeTempDir = (harnessId: string): string =>
  fs.mkdtempSync(path.join(os.tmpdir(), `sakti-discover-${harnessId}-`));

export const discoverHarnessConfigOptions = (
  input: DiscoverHarnessInput
): Effect.Effect<
  readonly ConfigOptionDto[],
  never,
  ChildProcessSpawner.ChildProcessSpawner
> =>
  Effect.gen(function* () {
    // A fresh, empty directory keeps the probe away from any project, so the
    // harness cannot pick up repo instructions or a `.agents` config.
    const cwd = makeTempDir(input.harnessId);
    const scope = yield* Scope.make();
    const catalog = yield* connect({
      command: harnessCommand(input.spec),
      cwd,
      dialect: input.dialect,
      onNotification: () => Effect.void,
    }).pipe(
      Scope.provide(scope),
      Effect.flatMap((connection) => connection.ensureSession()),
      Effect.map((session) => session.configOptions),
      Effect.catch(() => Effect.succeed<readonly ConfigOptionDto[]>([]))
    );
    yield* Scope.close(scope, Exit.void);
    fs.rmSync(cwd, { force: true, recursive: true });
    return catalog;
  });
