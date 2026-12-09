import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

import type { OnboardingStatusDto } from "../protocol.ts";
import { readScriptsConfig } from "../scripts/scripts-config.ts";

const GIT_TIMEOUT_MS = 2000;

/**
 * True when `dir` is a git repository with at least one commit
 * (`git rev-parse --verify HEAD` succeeds; a fresh `git init` has none).
 */
const hasGitCommit = (dir: string): boolean => {
  try {
    execFileSync("git", ["rev-parse", "--verify", "HEAD"], {
      cwd: dir,
      stdio: "ignore",
      timeout: GIT_TIMEOUT_MS,
    });
    return true;
  } catch {
    return false;
  }
};

const pathExists = (candidate: string): boolean => {
  try {
    fs.statSync(candidate);
    return true;
  } catch {
    return false;
  }
};

/**
 * Inspects a workspace directory for the v1 onboarding artifacts: a git
 * commit, `AGENTS.md`, `.agents/sakti.json` (falling back to the legacy
 * `.agents/scripts.json`), and declared scripts. Fails
 * soft on every probe so uninitialized or unreadable folders still yield a
 * usable status instead of an error.
 */
export const inspectOnboarding = (dir: string): OnboardingStatusDto => ({
  hasAgentsMd: pathExists(path.join(dir, "AGENTS.md")),
  hasGitCommit: pathExists(dir) && hasGitCommit(dir),
  hasAgentsScripts:
    pathExists(path.join(dir, ".agents", "sakti.json")) ||
    pathExists(path.join(dir, ".agents", "scripts.json")),
  scripts: readScriptsConfig(dir),
});
