import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { describe, expect, it } from "vite-plus/test";

import {
  isSpecifyEditablePath,
  listMissionSpecFiles,
  missionSlugFromId,
  missionSpecDirRelative,
} from "../spec-files.ts";

const makeTempDir = (): string =>
  fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), "sakti-spec-")));

/** Writes `<root>/.agents/missions/<slug>/<relPath>` and returns the worktree root. */
const writeSpecFile = (
  root: string,
  slug: string,
  relPath: string,
  content = "# spec\n",
): string => {
  const absolutePath = path.join(root, ".agents", "missions", slug, relPath);
  fs.mkdirSync(path.dirname(absolutePath), { recursive: true });
  fs.writeFileSync(absolutePath, content);
  return absolutePath;
};

describe("missionSlugFromId", () => {
  it("takes the substring after the first colon", () => {
    expect(missionSlugFromId("proj:sakti-multi-file-specs")).toBe("sakti-multi-file-specs");
    expect(missionSlugFromId("proj:nested:slug")).toBe("nested:slug");
  });

  it("falls back to the whole id when there is no colon", () => {
    expect(missionSlugFromId("plan")).toBe("plan");
    expect(missionSlugFromId("")).toBe("");
  });
});

describe("missionSpecDirRelative", () => {
  it("anchors specs under .agents/missions/<slug>", () => {
    expect(missionSpecDirRelative("my-mission")).toBe(".agents/missions/my-mission");
  });
});

describe("isSpecifyEditablePath", () => {
  const worktree = "/workspace/worktrees/sakti-my-mission";
  const slug = "my-mission";

  it("allows Markdown spec files inside the Mission spec directory", () => {
    expect(isSpecifyEditablePath(".agents/missions/my-mission/spec.md", worktree, slug)).toBe(true);
    expect(isSpecifyEditablePath(".agents/missions/my-mission/Plan.md", worktree, slug)).toBe(true);
    expect(isSpecifyEditablePath(".agents/missions/my-mission/SPEC.MD", worktree, slug)).toBe(true);
    expect(
      isSpecifyEditablePath(".agents/missions/my-mission/tickets/01-db.md", worktree, slug),
    ).toBe(true);
    expect(
      isSpecifyEditablePath(
        `${worktree}/.agents/missions/my-mission/tickets/nested/deep.md`,
        worktree,
        slug,
      ),
    ).toBe(true);
  });

  it("matches .agents/missions/ case-insensitively and the slug case-insensitively", () => {
    expect(isSpecifyEditablePath(".Agents/Missions/My-Mission/spec.md", worktree, slug)).toBe(true);
    expect(
      isSpecifyEditablePath(".agents/missions/my-mission/spec.md", worktree, "My-Mission"),
    ).toBe(true);
  });

  it("rejects non-Markdown files, agent config, and other Mission slugs", () => {
    expect(isSpecifyEditablePath(".agents/missions/my-mission/notes.txt", worktree, slug)).toBe(
      false,
    );
    expect(isSpecifyEditablePath(".agents/scripts.json", worktree, slug)).toBe(false);
    expect(isSpecifyEditablePath(".agents/missions/my-mission-2/spec.md", worktree, slug)).toBe(
      false,
    );
    expect(isSpecifyEditablePath(".agents/missions/other-mission/spec.md", worktree, slug)).toBe(
      false,
    );
    expect(isSpecifyEditablePath("packages/server/src/index.ts", worktree, slug)).toBe(false);
    expect(isSpecifyEditablePath("README.md", worktree, slug)).toBe(false);
  });

  it("rejects empty paths, escapes, .git, and node_modules", () => {
    expect(isSpecifyEditablePath("", worktree, slug)).toBe(false);
    expect(isSpecifyEditablePath("   ", worktree, slug)).toBe(false);
    expect(
      isSpecifyEditablePath("../outside/.agents/missions/my-mission/spec.md", worktree, slug),
    ).toBe(false);
    expect(isSpecifyEditablePath("/etc/passwd.md", worktree, slug)).toBe(false);
    expect(isSpecifyEditablePath(".git/config.md", worktree, slug)).toBe(false);
    expect(
      isSpecifyEditablePath("node_modules/pkg/.agents/missions/my-mission/spec.md", worktree, slug),
    ).toBe(false);
    expect(isSpecifyEditablePath(".agents/missions/my-mission", worktree, slug)).toBe(false);
    expect(isSpecifyEditablePath(".agents/missions/my-mission/spec.md", worktree, "")).toBe(false);
  });
});

describe("listMissionSpecFiles", () => {
  it("returns an empty list when the Mission spec directory does not exist", () => {
    const root = makeTempDir();
    try {
      expect(listMissionSpecFiles(root, "missing-mission")).toStrictEqual([]);
      expect(listMissionSpecFiles(path.join(root, "nope"), "missing-mission")).toStrictEqual([]);
    } finally {
      fs.rmSync(root, { force: true, recursive: true });
    }
  });

  it("lists .md files with root Plan.md/spec.md/README.md first, then nested lexicographically", () => {
    const root = makeTempDir();
    const slug = "my-mission";
    try {
      writeSpecFile(root, slug, "tickets/02-api.md", "# api\n");
      writeSpecFile(root, slug, "tickets/01-db.md", "# db\n");
      writeSpecFile(root, slug, "README.md", "# readme\n");
      writeSpecFile(root, slug, "spec.md", "# spec\n");
      writeSpecFile(root, slug, "Plan.md", "# plan\n");
      // Ignored: non-Markdown, hidden dotfiles/directories, and symlinks.
      writeSpecFile(root, slug, "notes.txt", "not markdown\n");
      writeSpecFile(root, slug, ".draft.md", "# hidden\n");
      writeSpecFile(root, slug, ".cache/tickets.md", "# hidden dir\n");
      fs.symlinkSync(
        path.join(root, ".agents", "missions", slug, "Plan.md"),
        path.join(root, ".agents", "missions", slug, "Linked.md"),
      );

      const files = listMissionSpecFiles(root, slug);
      expect(files.map((file) => file.path)).toStrictEqual([
        "Plan.md",
        "spec.md",
        "README.md",
        "tickets/01-db.md",
        "tickets/02-api.md",
      ]);
      expect(files[0]?.content).toBe("# plan\n");
      expect(files[3]?.content).toBe("# db\n");
    } finally {
      fs.rmSync(root, { force: true, recursive: true });
    }
  });

  it("sorts root spec files case-insensitively and ignores other Mission slug directories", () => {
    const root = makeTempDir();
    try {
      writeSpecFile(root, "alpha", "readme.md", "# alpha readme\n");
      writeSpecFile(root, "alpha", "PLAN.md", "# alpha plan\n");
      writeSpecFile(root, "beta", "spec.md", "# beta spec\n");

      expect(listMissionSpecFiles(root, "alpha").map((file) => file.path)).toStrictEqual([
        "PLAN.md",
        "readme.md",
      ]);
      expect(listMissionSpecFiles(root, "beta").map((file) => file.path)).toStrictEqual([
        "spec.md",
      ]);
    } finally {
      fs.rmSync(root, { force: true, recursive: true });
    }
  });
});
