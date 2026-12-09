import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { describe, expect, it } from "vite-plus/test";

import { hasCleanWorktree, listUnmergedPaths, runGit } from "../../worktree/git.ts";
import {
  allocateWorkerWorktree,
  commitMissionContractChanges,
  commitMissionSpecFiles,
  integrateWorkerAttempt,
  removeWorkerWorktree,
} from "../branch-integrator.ts";

const MISSION_BRANCH = "sakti/mission";
const MISSION_WORKTREE_DIR = "mission";

const git = (cwd: string, args: readonly string[]): string =>
  execFileSync("git", [...args], { cwd, encoding: "utf-8" });

interface Fixture {
  /** Throwaway parent directory holding the project repo and its Mission worktree. */
  readonly dir: string;
  readonly root: string;
  readonly missionWorktree: string;
  /** Commit the worker branches start from. */
  readonly baseSha: string;
}

/**
 * Temp project repo with one commit, a `sakti/mission` branch, and a Mission
 * worktree on it. The gitignored `node_modules` stays in the project root as
 * a realistic repo state, but it must no longer be linked into workers.
 */
const makeFixture = (): Fixture => {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "sakti-integrator-")));
  const root = path.join(dir, "repo");
  fs.mkdirSync(root);
  git(root, ["init", "-q", "-b", "main"]);
  git(root, ["config", "user.email", "test@example.com"]);
  git(root, ["config", "user.name", "Test"]);
  fs.writeFileSync(path.join(root, ".gitignore"), ".sakti-worktrees\nnode_modules\n");
  fs.writeFileSync(path.join(root, "README.md"), "v1\n");
  fs.mkdirSync(path.join(root, "node_modules", "left-pad"), { recursive: true });
  fs.writeFileSync(
    path.join(root, "node_modules", "left-pad", "index.js"),
    "module.exports = 1;\n",
  );
  git(root, ["add", "."]);
  git(root, ["commit", "-q", "-m", "init"]);

  const baseSha = git(root, ["rev-parse", "HEAD"]).trim();
  git(root, ["branch", MISSION_BRANCH]);
  const missionWorktree = path.join(dir, MISSION_WORKTREE_DIR);
  git(root, ["worktree", "add", "-q", missionWorktree, MISSION_BRANCH]);
  return { baseSha, dir, missionWorktree, root };
};

const branchSha = (repoRoot: string, branch: string): string =>
  git(repoRoot, ["rev-parse", "--verify", `refs/heads/${branch}`]).trim();

describe("allocateWorkerWorktree", () => {
  it("branches a unique worktree per attempt from the mission branch", () => {
    const fixture = makeFixture();
    const first = allocateWorkerWorktree({
      attemptNumber: 1,
      missionBranch: MISSION_BRANCH,
      projectRoot: fixture.root,
      taskKey: "Auth Store",
    });

    expect(first.ok).toBe(true);
    if (!first.ok) {
      return;
    }
    expect(first.branch).toMatch(/^sakti\/w\/auth-store-1-[0-9a-f]{8}$/u);
    expect(first.branch).not.toBe(MISSION_BRANCH);
    const workersRoot = path.join(fixture.root, ".sakti-worktrees", "workers");
    expect(first.worktreePath.startsWith(workersRoot)).toBe(true);
    expect(fs.existsSync(path.join(first.worktreePath, "README.md"))).toBe(true);
    expect(git(first.worktreePath, ["rev-parse", "--abbrev-ref", "HEAD"]).trim()).toBe(
      first.branch,
    );
    // The worker branch starts at the Mission branch tip, not a stale ref.
    expect(branchSha(fixture.root, first.branch)).toBe(fixture.baseSha);
    expect(branchSha(fixture.root, MISSION_BRANCH)).toBe(fixture.baseSha);
    // Dependency caches are never symlinked into worker worktrees.
    expect(fs.existsSync(path.join(first.worktreePath, "node_modules"))).toBe(false);

    const second = allocateWorkerWorktree({
      attemptNumber: 1,
      missionBranch: MISSION_BRANCH,
      projectRoot: fixture.root,
      taskKey: "Auth Store",
    });
    expect(second.ok).toBe(true);
    if (!second.ok) {
      return;
    }
    expect(second.branch).not.toBe(first.branch);
    expect(second.worktreePath).not.toBe(first.worktreePath);
  });

  it("reports a clean failure for an unknown mission branch or a bad attempt", () => {
    const fixture = makeFixture();

    const unknownBranch = allocateWorkerWorktree({
      attemptNumber: 1,
      missionBranch: "sakti/missing",
      projectRoot: fixture.root,
      taskKey: "store",
    });
    if (unknownBranch.ok) {
      throw new Error("expected an unknown mission branch to fail allocation");
    }
    expect(unknownBranch.message.length).toBeGreaterThan(0);

    const badAttempt = allocateWorkerWorktree({
      attemptNumber: 0,
      missionBranch: MISSION_BRANCH,
      projectRoot: fixture.root,
      taskKey: "store",
    });
    if (badAttempt.ok) {
      throw new Error("expected attemptNumber 0 to fail allocation");
    }
    expect(badAttempt.message).toContain("attemptNumber");
  });
});

describe("integrateWorkerAttempt", () => {
  it("auto-commits dirty worker files and merge-commits them into the mission branch", () => {
    const fixture = makeFixture();
    const worker = allocateWorkerWorktree({
      attemptNumber: 1,
      missionBranch: MISSION_BRANCH,
      projectRoot: fixture.root,
      taskKey: "auth-store",
    });
    if (!worker.ok) {
      throw new Error(worker.message);
    }

    // The worker never committed: the integrator must commit for it.
    fs.writeFileSync(path.join(worker.worktreePath, "auth-store.ts"), "export const store = 1;\n");
    fs.mkdirSync(path.join(worker.worktreePath, "src"));
    fs.writeFileSync(
      path.join(worker.worktreePath, "src", "extra.ts"),
      "export const extra = 2;\n",
    );

    const integrated = integrateWorkerAttempt({
      baseCommitSha: fixture.baseSha,
      missionBranch: MISSION_BRANCH,
      missionWorktreePath: fixture.missionWorktree,
      workerBranch: worker.branch,
      workerWorktreePath: worker.worktreePath,
    });
    if (!integrated.ok) {
      throw new Error(integrated.message);
    }

    expect(integrated.conflicted).toBe(false);
    expect(integrated.commitSha).not.toBe(fixture.baseSha);
    expect([...integrated.changedFiles].sort()).toStrictEqual(["auth-store.ts", "src/extra.ts"]);
    expect(integrated.diffStatText).toContain("auth-store.ts");
    expect(git(worker.worktreePath, ["rev-parse", "HEAD"]).trim()).toBe(integrated.commitSha);
    expect(hasCleanWorktree(worker.worktreePath)).toBe(true);

    // The Mission worktree received the files through a real merge commit.
    expect(fs.existsSync(path.join(fixture.missionWorktree, "auth-store.ts"))).toBe(true);
    expect(hasCleanWorktree(fixture.missionWorktree)).toBe(true);
    expect(
      git(fixture.missionWorktree, ["rev-list", "--parents", "-n", "1", integrated.mergeCommitSha])
        .trim()
        .split(" "),
    ).toHaveLength(3);
    expect(
      runGit(fixture.missionWorktree, [
        "merge-base",
        "--is-ancestor",
        integrated.commitSha,
        integrated.mergeCommitSha,
      ]).ok,
    ).toBe(true);
  });

  it("detects a conflict, reports its paths, and aborts the merge cleanly", () => {
    const fixture = makeFixture();
    const worker = allocateWorkerWorktree({
      attemptNumber: 2,
      missionBranch: MISSION_BRANCH,
      projectRoot: fixture.root,
      taskKey: "readme",
    });
    if (!worker.ok) {
      throw new Error(worker.message);
    }

    // Mission branch moves forward while the worker edits the same file.
    fs.writeFileSync(path.join(fixture.missionWorktree, "README.md"), "mission\n");
    git(fixture.missionWorktree, ["add", "README.md"]);
    git(fixture.missionWorktree, ["commit", "-q", "-m", "mission side"]);
    fs.writeFileSync(path.join(worker.worktreePath, "README.md"), "worker\n");

    const integrated = integrateWorkerAttempt({
      baseCommitSha: fixture.baseSha,
      missionBranch: MISSION_BRANCH,
      missionWorktreePath: fixture.missionWorktree,
      workerBranch: worker.branch,
      workerWorktreePath: worker.worktreePath,
    });
    if (integrated.ok) {
      throw new Error("expected a conflicted merge");
    }

    expect(integrated.conflicted).toBe(true);
    expect(integrated.conflictPaths).toStrictEqual(["README.md"]);
    expect(integrated.changedFiles).toStrictEqual(["README.md"]);
    expect(integrated.commitSha.length).toBeGreaterThan(0);
    expect(integrated.message).toContain("README.md");

    // The abort left the Mission worktree exactly as it was.
    expect(listUnmergedPaths(fixture.missionWorktree)).toStrictEqual([]);
    expect(hasCleanWorktree(fixture.missionWorktree)).toBe(true);
    expect(
      runGit(fixture.missionWorktree, ["rev-parse", "--verify", "--quiet", "MERGE_HEAD"]).ok,
    ).toBe(false);
    expect(fs.readFileSync(path.join(fixture.missionWorktree, "README.md"), "utf-8")).toBe(
      "mission\n",
    );
  });
});

describe("commitMissionContractChanges", () => {
  const CONTRACT_FILE = "src/contracts.ts";

  it("commits dirty contract files onto the mission branch", () => {
    const fixture = makeFixture();
    fs.mkdirSync(path.join(fixture.missionWorktree, "src"), { recursive: true });
    fs.writeFileSync(
      path.join(fixture.missionWorktree, CONTRACT_FILE),
      "export type Frozen = 1;\n",
    );
    fs.writeFileSync(path.join(fixture.missionWorktree, "README.md"), "frozen\n");

    const committed = commitMissionContractChanges({
      message: "chore(contract): freeze auth interfaces",
      missionBranch: MISSION_BRANCH,
      missionWorktreePath: fixture.missionWorktree,
    });
    if (!committed.ok) {
      throw new Error(committed.message);
    }

    expect(committed.committed).toBe(true);
    expect(committed.commitSha).not.toBe(fixture.baseSha);
    // The freeze must land on the Mission branch itself: workers cut their
    // worktrees from that ref, not from the dirty working tree.
    expect(branchSha(fixture.root, MISSION_BRANCH)).toBe(committed.commitSha);
    expect(hasCleanWorktree(fixture.missionWorktree)).toBe(true);
    expect(
      git(fixture.root, ["ls-tree", "-r", "--name-only", committed.commitSha]).split("\n"),
    ).toEqual(expect.arrayContaining([CONTRACT_FILE, "README.md"]));
    expect(git(fixture.root, ["show", `${committed.commitSha}:README.md`])).toBe("frozen\n");
    expect(git(fixture.root, ["log", "-1", "--format=%s", committed.commitSha]).trim()).toBe(
      "chore(contract): freeze auth interfaces",
    );

    // A second dirty batch without an explicit message uses the default one.
    fs.writeFileSync(path.join(fixture.missionWorktree, "protocol.ts"), "export type Dto = 2;\n");
    const defaulted = commitMissionContractChanges({
      missionBranch: MISSION_BRANCH,
      missionWorktreePath: fixture.missionWorktree,
    });
    if (!defaulted.ok) {
      throw new Error(defaulted.message);
    }
    expect(defaulted.committed).toBe(true);
    expect(branchSha(fixture.root, MISSION_BRANCH)).toBe(defaulted.commitSha);
    expect(git(fixture.root, ["log", "-1", "--format=%s", defaulted.commitSha]).trim()).toBe(
      "chore: freeze contract interfaces",
    );
  });

  it("is a no-op that returns HEAD when the mission worktree is clean", () => {
    const fixture = makeFixture();

    const result = commitMissionContractChanges({
      missionBranch: MISSION_BRANCH,
      missionWorktreePath: fixture.missionWorktree,
    });
    if (!result.ok) {
      throw new Error(result.message);
    }
    expect(result.committed).toBe(false);
    expect(result.commitSha).toBe(fixture.baseSha);
    expect(branchSha(fixture.root, MISSION_BRANCH)).toBe(fixture.baseSha);
  });

  it("fails cleanly for a non-git path and for unresolved merge conflicts", () => {
    const fixture = makeFixture();
    const plainDir = path.join(fixture.dir, "not-a-repo");
    fs.mkdirSync(plainDir);

    const outsideRepo = commitMissionContractChanges({
      missionBranch: MISSION_BRANCH,
      missionWorktreePath: plainDir,
    });
    if (outsideRepo.ok) {
      throw new Error("expected a non-git path to fail the freeze commit");
    }
    expect(outsideRepo.message).toContain("not a git repository");

    // Leave a real merge conflict behind and refuse to commit that tree.
    fs.writeFileSync(path.join(fixture.missionWorktree, "README.md"), "mission\n");
    git(fixture.missionWorktree, ["commit", "-q", "-m", "mission side", "README.md"]);
    fs.writeFileSync(path.join(fixture.root, "README.md"), "main side\n");
    git(fixture.root, ["commit", "-q", "-m", "main side", "README.md"]);
    expect(runGit(fixture.missionWorktree, ["merge", "main"]).ok).toBe(false);
    expect(listUnmergedPaths(fixture.missionWorktree)).toStrictEqual(["README.md"]);

    const conflicted = commitMissionContractChanges({
      missionBranch: MISSION_BRANCH,
      missionWorktreePath: fixture.missionWorktree,
    });
    if (conflicted.ok) {
      throw new Error("expected a conflicted mission worktree to fail the freeze commit");
    }
    expect(conflicted.message).toContain("unresolved merge conflicts");
    expect(git(fixture.missionWorktree, ["rev-parse", "HEAD"]).trim()).toBe(
      branchSha(fixture.root, MISSION_BRANCH),
    );
  });
});

describe("commitMissionSpecFiles", () => {
  const SPEC_SLUG = "alpha";
  const specDirRelative = `.agents/missions/${SPEC_SLUG}`;

  const writeSpecFiles = (missionWorktree: string): void => {
    const specDir = path.join(missionWorktree, ".agents", "missions", SPEC_SLUG);
    fs.mkdirSync(path.join(specDir, "tickets"), { recursive: true });
    fs.writeFileSync(path.join(specDir, "spec.md"), "# Spec\n\nBuild the thing.\n");
    fs.writeFileSync(path.join(specDir, "tickets", "01-alpha.md"), "# Ticket\n");
  };

  it("commits untracked spec files so worker worktrees inherit them, leaving other WIP alone", () => {
    const fixture = makeFixture();
    writeSpecFiles(fixture.missionWorktree);
    fs.writeFileSync(path.join(fixture.missionWorktree, "notes.md"), "wip\n");

    const result = commitMissionSpecFiles({
      missionBranch: MISSION_BRANCH,
      missionSlug: SPEC_SLUG,
      missionWorktreePath: fixture.missionWorktree,
    });

    expect(result.ok).toBe(true);
    if (!result.ok) {
      throw new Error(result.message);
    }
    expect(result.committed).toBe(true);
    expect(result.commitSha).not.toBe(fixture.baseSha);
    const listed = git(fixture.root, ["ls-tree", "-r", "--name-only", MISSION_BRANCH]);
    expect(listed).toContain(`${specDirRelative}/spec.md`);
    expect(listed).toContain(`${specDirRelative}/tickets/01-alpha.md`);
    expect(listed).not.toContain("notes.md");
    // Unrelated WIP stays dirty in the Mission worktree.
    expect(git(fixture.missionWorktree, ["status", "--porcelain"])).toContain("notes.md");

    // A worker worktree cut after the commit starts with the spec on disk.
    const worker = allocateWorkerWorktree({
      attemptNumber: 1,
      missionBranch: MISSION_BRANCH,
      projectRoot: fixture.root,
      taskKey: "Alpha",
    });
    expect(worker.ok).toBe(true);
    if (!worker.ok) {
      throw new Error(worker.message);
    }
    expect(
      fs.readFileSync(
        path.join(worker.worktreePath, ".agents", "missions", SPEC_SLUG, "spec.md"),
        "utf-8",
      ),
    ).toContain("Build the thing.");
  });

  it("is a no-op without spec files and once they are already committed", () => {
    const fixture = makeFixture();

    const missing = commitMissionSpecFiles({
      missionBranch: MISSION_BRANCH,
      missionSlug: SPEC_SLUG,
      missionWorktreePath: fixture.missionWorktree,
    });
    expect(missing.ok).toBe(true);
    if (!missing.ok) {
      throw new Error(missing.message);
    }
    expect(missing.committed).toBe(false);
    expect(missing.commitSha).toBe(fixture.baseSha);

    writeSpecFiles(fixture.missionWorktree);
    const first = commitMissionSpecFiles({
      missionBranch: MISSION_BRANCH,
      missionSlug: SPEC_SLUG,
      missionWorktreePath: fixture.missionWorktree,
    });
    expect(first.ok).toBe(true);
    if (!first.ok) {
      throw new Error(first.message);
    }
    expect(first.committed).toBe(true);

    const second = commitMissionSpecFiles({
      missionBranch: MISSION_BRANCH,
      missionSlug: SPEC_SLUG,
      missionWorktreePath: fixture.missionWorktree,
    });
    expect(second.ok).toBe(true);
    if (!second.ok) {
      throw new Error(second.message);
    }
    expect(second.committed).toBe(false);
    expect(second.commitSha).toBe(first.commitSha);
  });

  it("force-adds a gitignored spec dir so workers still inherit the spec", () => {
    const fixture = makeFixture();
    fs.appendFileSync(
      path.join(fixture.missionWorktree, ".gitignore"),
      ".agents/\n",
    );
    writeSpecFiles(fixture.missionWorktree);

    const result = commitMissionSpecFiles({
      missionBranch: MISSION_BRANCH,
      missionSlug: SPEC_SLUG,
      missionWorktreePath: fixture.missionWorktree,
    });

    expect(result.ok).toBe(true);
    if (!result.ok) {
      throw new Error(result.message);
    }
    expect(result.committed).toBe(true);
    const listed = git(fixture.root, ["ls-tree", "-r", "--name-only", MISSION_BRANCH]);
    expect(listed).toContain(`${specDirRelative}/spec.md`);
  });
});

describe("removeWorkerWorktree", () => {
  it("removes the worktree and its branch, and stays idempotent", () => {
    const fixture = makeFixture();
    const worker = allocateWorkerWorktree({
      attemptNumber: 1,
      missionBranch: MISSION_BRANCH,
      projectRoot: fixture.root,
      taskKey: "cleanup",
    });
    if (!worker.ok) {
      throw new Error(worker.message);
    }

    const removed = removeWorkerWorktree({
      projectRoot: fixture.root,
      workerBranch: worker.branch,
      workerWorktreePath: worker.worktreePath,
    });
    expect(removed.ok).toBe(true);
    expect(fs.existsSync(worker.worktreePath)).toBe(false);
    expect(
      runGit(fixture.root, ["rev-parse", "--verify", "--quiet", `refs/heads/${worker.branch}`]).ok,
    ).toBe(false);

    const again = removeWorkerWorktree({
      projectRoot: fixture.root,
      workerBranch: worker.branch,
      workerWorktreePath: worker.worktreePath,
    });
    expect(again.ok).toBe(true);
  });
});
