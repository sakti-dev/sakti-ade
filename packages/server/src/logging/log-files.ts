import fs from "node:fs";
import path from "node:path";

/**
 * Per-boot log files: the boot boundary is the file boundary, so "what did
 * this boot do" is `cat`, cross-restart diagnosis reads the previous boot's
 * file, and disk stays bounded by keeping the newest N boots.
 *
 *     .logs/
 *       server-2026-12-11T02-14-07.000Z.ndjson
 *       ui-2026-12-11T02-14-07.000Z.ndjson
 *       server-current.ndjson -> server-2026-12-11T02-14-07.000Z.ndjson
 *
 * `bootId` is the boot's ISO timestamp (colons sanitized). Retention counts
 * boots (including the current one); a boot's rolled part files
 * (`*.ndjson.1`) are deleted with their boot. Legacy flat files from before
 * the per-boot scheme are removed on first boot after the upgrade.
 */

const LOG_KINDS = ["server", "ui"] as const;

const LEGACY_LOG_FILES = ["server.log", "ui.log", "desktop-dev.log"] as const;

export const DEFAULT_KEEP_BOOTS = 10;

export interface BootLogFiles {
  readonly serverLogPath: string;
  readonly uiLogPath: string;
}

export const bootIdFor = (now: Date = new Date()): string =>
  now.toISOString().replaceAll(":", "-");

/** The NDJSON file name for one boot of one log kind. */
export const bootLogFileName = (kind: string, bootId: string): string =>
  `${kind}-${bootId}.ndjson`;

/** Groups a directory's log files by boot (`x.ndjson.1` rolls into `x`). */
const bootGroups = (
  names: readonly string[],
  kind: string
): readonly string[] => {
  const bootKeys = new Set<string>();
  for (const name of names) {
    const match = new RegExp(`^${kind}-(.+)\\.ndjson(\\.\\d+)?$`, "u").exec(
      name
    );
    if (match !== null) {
      bootKeys.add(match[1] ?? "");
    }
  }
  return [...bootKeys].sort().reverse();
};

const removeQuietly = (target: string): void => {
  try {
    fs.rmSync(target, { force: true, recursive: true });
  } catch {
    // keep going: retention must never block a boot
  }
};

/**
 * Creates this boot's log files, prunes old boots (keeping `keepBoots`
 * including this one), removes legacy flat logs, and points each kind's
 * `*-current.ndjson` symlink at this boot's file.
 */
export const prepareBootLogFiles = (input: {
  readonly logsDir: string;
  readonly bootId: string;
  readonly keepBoots?: number | undefined;
}): BootLogFiles => {
  const keep = input.keepBoots ?? DEFAULT_KEEP_BOOTS;
  fs.mkdirSync(input.logsDir, { recursive: true });

  for (const legacy of LEGACY_LOG_FILES) {
    const legacyPath = path.join(input.logsDir, legacy);
    if (fs.existsSync(legacyPath)) {
      removeQuietly(legacyPath);
    }
  }

  const names = fs
    .readdirSync(input.logsDir)
    .filter((name) => LOG_KINDS.some((kind) => name.startsWith(`${kind}-`)));

  const paths: Record<string, string> = {};
  for (const kind of LOG_KINDS) {
    const fileName = bootLogFileName(kind, input.bootId);
    const filePath = path.join(input.logsDir, fileName);
    // The current boot's file exists from boot, symlink included, even before
    // the first write lands.
    fs.closeSync(fs.openSync(filePath, "a"));
    paths[kind] = filePath;
    const stale = bootGroups(names, kind).slice(Math.max(keep - 1, 0));
    for (const bootKey of stale) {
      removeQuietly(path.join(input.logsDir, bootLogFileName(kind, bootKey)));
      // Rolled part files share the boot key's prefix.
      for (const name of names) {
        if (name.startsWith(`${kind}-${bootKey}.ndjson.`)) {
          removeQuietly(path.join(input.logsDir, name));
        }
      }
    }
    const currentLink = path.join(input.logsDir, `${kind}-current.ndjson`);
    removeQuietly(currentLink);
    try {
      fs.symlinkSync(fileName, currentLink);
    } catch {
      // A failed symlink must not fail the boot.
    }
  }

  return { serverLogPath: paths["server"] ?? "", uiLogPath: paths["ui"] ?? "" };
};
