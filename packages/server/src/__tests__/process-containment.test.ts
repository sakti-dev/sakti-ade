import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import * as NodeChildProcessSpawner from "@effect/platform-node-shared/NodeChildProcessSpawner";
import * as NodeFileSystem from "@effect/platform-node/NodeFileSystem";
import * as NodePath from "@effect/platform-node/NodePath";
import { Effect, Exit, Layer, Scope, Stream } from "effect";
import { ChildProcess, ChildProcessSpawner } from "effect/process";
import { describe, expect, it } from "vite-plus/test";

import {
  linuxCgroupV2Available,
  listDescendantPids,
  makeProcessContainment,
} from "../harness/process-containment.ts";

const isProcessAlive = (pid: number): boolean => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

const waitForCondition = (
  condition: () => boolean,
  label: string,
  timeoutMs = 10_000
): Promise<void> =>
  new Promise((resolve, reject) => {
    const startedAt = Date.now();
    const interval = setInterval(() => {
      if (condition()) {
        clearInterval(interval);
        resolve();
        return;
      }
      if (Date.now() - startedAt > timeoutMs) {
        clearInterval(interval);
        reject(new Error(`timed out waiting for ${label}`));
      }
    }, 10);
  });

const GRANDCHILD_SCRIPT = `import { spawn } from "node:child_process";
const grandchild =
  process.platform === "win32"
    ? spawn(process.execPath, ["-e", "setInterval(() => {}, 1000)"], {
        detached: true,
        stdio: "ignore",
      })
    : spawn("sleep", ["120"], { detached: true, stdio: "ignore" });
grandchild.unref();
process.stdout.write("GRANDCHILD:" + grandchild.pid + "\\n");
setInterval(() => {}, 1000);
`;

describe("process-containment", () => {
  it("merges detached + forceKillAfter spawn options into the command", () => {
    const containment = makeProcessContainment(
      ChildProcess.make("sleep", ["30"])
    );
    expect(containment.command._tag).toBe("StandardCommand");
    if (containment.command._tag === "StandardCommand") {
      expect(containment.command.options.detached).toBe(
        process.platform !== "win32"
      );
      expect(containment.command.options.forceKillAfter).toBe("5 seconds");
    }
    containment.dispose();
  });

  it("reaps the whole process tree, including a detached grandchild, on scope close", async () => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), "sakti-containment-"));
    const scriptPath = path.join(dir, "child.mjs");
    fs.writeFileSync(scriptPath, GRANDCHILD_SCRIPT);
    const scope = Effect.runSync(Scope.make());
    try {
      const program = Effect.gen(function* () {
        const spawner = yield* ChildProcessSpawner.ChildProcessSpawner;
        const containment = makeProcessContainment(
          ChildProcess.make(process.execPath, [scriptPath])
        );
        const proc = yield* spawner.spawn(containment.command);
        containment.setPid(Number(proc.pid));
        yield* containment.addFinalizer(scope);
        const line = yield* Stream.runHead(
          Stream.splitLines(Stream.decodeText(proc.stdout))
        );
        return { pid: Number(proc.pid), line };
      }).pipe(
        Effect.provide(
          NodeChildProcessSpawner.layer.pipe(
            Layer.provideMerge(
              Layer.mergeAll(NodeFileSystem.layer, NodePath.layer)
            )
          )
        )
      );

      const { pid, line } = await Effect.runPromise(
        program.pipe(Scope.provide(scope))
      );
      const grandchildMatch =
        line._tag === "Some" ? /GRANDCHILD:(\d+)/u.exec(line.value) : null;
      expect(grandchildMatch).not.toBeNull();
      const grandchildPid = Number(grandchildMatch?.[1]);

      expect(isProcessAlive(pid)).toBe(true);
      expect(isProcessAlive(grandchildPid)).toBe(true);
      // The detached grandchild is a direct descendant of the leader.
      if (process.platform !== "win32") {
        expect(listDescendantPids(pid)).toContain(grandchildPid);
      }

      // Closing the connection scope must tear down the entire tree.
      await Effect.runPromise(Scope.close(scope, Exit.void));
      await waitForCondition(
        () => !isProcessAlive(pid) && !isProcessAlive(grandchildPid),
        "process tree teardown"
      );
    } finally {
      await Effect.runPromise(Effect.ignore(Scope.close(scope, Exit.void)));
      fs.rmSync(dir, { recursive: true, force: true });
    }
  });

  it("reports cgroup v2 availability without throwing", () => {
    expect(typeof linuxCgroupV2Available()).toBe("boolean");
  });
});
