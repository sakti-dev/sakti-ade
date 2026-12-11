import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { describe, expect, it } from "vite-plus/test";

import {
  bootIdFor,
  bootLogFileName,
  prepareBootLogFiles,
} from "../log-files.ts";

const withLogsDir = (fn: (logsDir: string) => void): void => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-logfiles-"));
  try {
    fn(dir);
  } finally {
    fs.rmSync(dir, { force: true, recursive: true });
  }
};

describe("bootIdFor", () => {
  it("sanitizes the ISO timestamp for file names", () => {
    expect(bootIdFor(new Date("2026-12-11T02:14:07.123Z"))).toBe(
      "2026-12-11T02-14-07.123Z"
    );
  });
});

describe("prepareBootLogFiles", () => {
  it("creates both kinds' files and points current at this boot", () => {
    withLogsDir((logsDir) => {
      const bootId = bootIdFor();
      const files = prepareBootLogFiles({ bootId, logsDir });
      expect(files.serverLogPath).toBe(
        path.join(logsDir, bootLogFileName("server", bootId))
      );
      expect(files.uiLogPath).toBe(
        path.join(logsDir, bootLogFileName("ui", bootId))
      );
      expect(fs.readlinkSync(path.join(logsDir, "server-current.ndjson"))).toBe(
        bootLogFileName("server", bootId)
      );
      expect(fs.readlinkSync(path.join(logsDir, "ui-current.ndjson"))).toBe(
        bootLogFileName("ui", bootId)
      );
    });
  });

  it("keeps the newest boots and prunes the rest, including part files", () => {
    withLogsDir((logsDir) => {
      for (const index of [1, 2, 3]) {
        fs.writeFileSync(
          path.join(logsDir, `server-2026-12-0${index}.ndjson`),
          `boot ${index}\n`
        );
      }
      // A rolled part file under a boot that retention will prune.
      fs.writeFileSync(
        path.join(logsDir, "server-2026-12-01.ndjson.2"),
        "pruned part\n"
      );
      // A rolled part file under a boot retention keeps.
      fs.writeFileSync(
        path.join(logsDir, "server-2026-12-03.ndjson.1"),
        "kept part\n"
      );
      fs.writeFileSync(
        path.join(logsDir, "server-2026-12-03.ndjson.1"),
        "rolled part\n"
      );
      prepareBootLogFiles({
        bootId: "2026-12-04T00-00-00.000Z",
        keepBoots: 2,
        logsDir,
      });

      const names = fs.readdirSync(logsDir).sort();
      expect(names).toContain("server-2026-12-03.ndjson");
      expect(names).toContain("server-2026-12-03.ndjson.1");
      // keepBoots: 2 = this boot + the newest prior one; older boots — with
      // their part files — go.
      expect(names).not.toContain("server-2026-12-01.ndjson");
      expect(names).not.toContain("server-2026-12-01.ndjson.2");
      expect(names).not.toContain("server-2026-12-02.ndjson");
      expect(names).toContain("server-2026-12-04T00-00-00.000Z.ndjson");
    });
  });

  it("removes legacy flat logs on the first boot after the upgrade", () => {
    withLogsDir((logsDir) => {
      fs.writeFileSync(path.join(logsDir, "server.log"), "old\n");
      fs.writeFileSync(path.join(logsDir, "ui.log"), "old\n");
      fs.writeFileSync(path.join(logsDir, "desktop-dev.log"), "old\n");
      prepareBootLogFiles({ bootId: bootIdFor(), logsDir });
      const names = fs.readdirSync(logsDir);
      expect(names).not.toContain("server.log");
      expect(names).not.toContain("ui.log");
      expect(names).not.toContain("desktop-dev.log");
    });
  });
});
