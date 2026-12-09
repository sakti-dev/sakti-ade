import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { describe, expect, it } from "vite-plus/test";

import { workerWorktreesRoot } from "../branch-integrator.ts";
import type { AttemptWorktreeRow } from "../orchestration-store.ts";
import {
  ORPHAN_GRACE_MS,
  sweepOrphanedWorktrees,
} from "../worktree-sweeper.ts";
import type { SweepableStore } from "../worktree-sweeper.ts";

const git = (cwd: string, args: readonly string[]): string =>
  execFileSync("git", [...args], { cwd, encoding: "utf-8" });

const makeTempDir = (prefix: string): string =>
  fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), prefix)));

/** A temp repo with one commit, so worktrees can be created from a HEAD. */
const makeRepo = (dir: string): string => {
  const root = path.join(dir, "repo");
  fs.mkdirSync(root);
  git(root, ["init", "-q", "-b", "main"]);
  git(root, ["config", "user.email", "test@example.com"]);
  git(root, ["config", "user.name", "Test"]);
  fs.writeFileSync(path.join(root, "README.md"), "root\n");
  git(root, ["add", "README.md"]);
  git(root, ["commit", "-q", "-m", "init"]);
  return root;
};

/** Adds a real `git worktree` checkout under the project's workers root. */
const addWorktree = (root: string, name: string): string => {
  const worktreePath = path.join(workerWorktreesRoot(root), name);
  fs.mkdirSync(workerWorktreesRoot(root), { recursive: true });
  git(root, [
    "worktree",
    "add",
    "-q",
    "-b",
    `sakti/w/${name}`,
    worktreePath,
    "main",
  ]);
  return fs.realpathSync(worktreePath);
};

const registeredWorktrees = (root: string): readonly string[] =>
  git(root, ["worktree", "list", "--porcelain"])
    .split("\n")
    .filter((line) => line.startsWith("worktree "))
    .map((line) => line.slice("worktree ".length).trim());

interface FakeStore extends SweepableStore {
  readonly released: string[];
}

const fakeStore = (attempts: readonly AttemptWorktreeRow[]): FakeStore => {
  const released: string[] = [];
  return {
    listAttemptWorktrees: () => [...attempts],
    markAttemptWorktreeReleased: (attemptId) => {
      released.push(attemptId);
    },
    released,
  };
};

const attemptRow = (
  input: Partial<AttemptWorktreeRow> & { readonly worktreePath: string }
): AttemptWorktreeRow => ({
  id: `attempt-${path.basename(input.worktreePath)}`,
  status: "completed",
  worktreeReleased: 0,
  ...input,
});

describe("sweepOrphanedWorktrees", () => {
  it("removes settled and unrouted worktrees, keeps the live one, and is idempotent", () => {
    const dir = makeTempDir("sakti-worktree-sweep-");
    const root = makeRepo(dir);
    const settledPath = addWorktree(root, "settled-1");
    const livePath = addWorktree(root, "live-1");
    // An unrouted leftover: a real worktree no attempt row mentions.
    const orphanPath = addWorktree(root, "orphan-1");

    const store = fakeStore([
      attemptRow({
        id: "a-settled",
        status: "completed",
        worktreePath: settledPath,
      }),
      attemptRow({ id: "a-live", status: "running", worktreePath: livePath }),
    ]);

    const first = sweepOrphanedWorktrees({
      now: () => Date.now() + ORPHAN_GRACE_MS + 60_000,
      projectRoot: root,
      store,
      workersRoot: workerWorktreesRoot(root),
    });

    expect([...first.removed].toSorted()).toEqual(
      [settledPath, orphanPath].toSorted()
    );
    expect(first.kept).toEqual([livePath]);
    expect(store.released).toEqual(["a-settled"]);
    expect(fs.existsSync(settledPath)).toBe(false);
    expect(fs.existsSync(orphanPath)).toBe(false);
    expect(fs.existsSync(livePath)).toBe(true);
    expect(registeredWorktrees(root)).not.toContain(settledPath);
    expect(registeredWorktrees(root)).toContain(livePath);

    // A second sweep finds nothing left to do: the settled attempt is marked
    // released and the orphan is gone.
    const releasedStore = fakeStore([
      attemptRow({
        id: "a-settled",
        status: "completed",
        worktreePath: settledPath,
        worktreeReleased: 1,
      }),
      attemptRow({ id: "a-live", status: "running", worktreePath: livePath }),
    ]);
    const second = sweepOrphanedWorktrees({
      now: () => Date.now() + ORPHAN_GRACE_MS + 60_000,
      projectRoot: root,
      store: releasedStore,
      workersRoot: workerWorktreesRoot(root),
    });
    expect(second.removed).toEqual([]);
    expect(second.kept).toEqual([livePath]);
    expect(releasedStore.released).toEqual([]);
  });

  it("never touches a parked attempt's worktree and spares fresh unrouted directories", () => {
    const dir = makeTempDir("sakti-worktree-sweep-keep-");
    const root = makeRepo(dir);
    const parkedPath = addWorktree(root, "parked-1");
    const freshOrphan = path.join(workerWorktreesRoot(root), "fresh-orphan");
    fs.mkdirSync(freshOrphan, { recursive: true });

    const store = fakeStore([
      attemptRow({
        id: "a-parked",
        status: "parked",
        worktreePath: parkedPath,
      }),
    ]);
    const outcome = sweepOrphanedWorktrees({
      projectRoot: root,
      store,
      workersRoot: workerWorktreesRoot(root),
    });

    expect(outcome.removed).toEqual([]);
    expect([...outcome.kept].toSorted()).toEqual(
      [freshOrphan, parkedPath].toSorted()
    );
    expect(store.released).toEqual([]);
    expect(fs.existsSync(parkedPath)).toBe(true);
    expect(fs.existsSync(freshOrphan)).toBe(true);
  });

  it("leaves an already released attempt alone", () => {
    const dir = makeTempDir("sakti-worktree-sweep-released-");
    const root = makeRepo(dir);
    const releasedPath = addWorktree(root, "released-1");
    const store = fakeStore([
      attemptRow({
        id: "a-released",
        status: "completed",
        worktreePath: releasedPath,
        worktreeReleased: 1,
      }),
    ]);

    const outcome = sweepOrphanedWorktrees({
      projectRoot: root,
      store,
      workersRoot: workerWorktreesRoot(root),
    });

    expect(outcome.removed).toEqual([]);
    expect(store.released).toEqual([]);
    expect(fs.existsSync(releasedPath)).toBe(true);
  });
});
