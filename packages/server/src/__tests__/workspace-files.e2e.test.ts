import { execFileSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

import { Effect, Exit, Scope } from "effect";
import { describe, expect, it } from "vite-plus/test";

import type {
  FileContentDto,
  FileDiffDto,
  FileSearchResultDto,
  WorkspaceFileTreeDto,
} from "../protocol.ts";
import { startRuntime } from "../runtime.ts";

const HARNESS_SCRIPT_PATH = path.resolve(
  import.meta.dirname,
  "../harness/mock-acp-harness.ts"
);

const AUTH = { authorization: "Bearer test-token" };

const makeTempDir = (prefix: string): string =>
  fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), prefix)));

const startTestRuntime = async (dir: string) => {
  const scope = Effect.runSync(Scope.make());
  const runtime = await Effect.runPromise(
    startRuntime({
      dbPath: path.join(dir, "history.sqlite3"),
      harnessScriptPath: HARNESS_SCRIPT_PATH,
      token: "test-token",
    }).pipe(Scope.provide(scope))
  );
  return { scope, runtime };
};

const git = (dir: string, args: readonly string[]): void => {
  execFileSync("git", [...args], { cwd: dir, stdio: "ignore" });
};

const initRepo = (dir: string): void => {
  git(dir, ["init", "-q", "-b", "main"]);
  git(dir, ["config", "user.email", "test@example.com"]);
  git(dir, ["config", "user.name", "Test"]);
};

const registerProject = async (
  baseUrl: string,
  rootPath: string,
  defaultBranch?: string
): Promise<string> => {
  const response = await fetch(`${baseUrl}/projects`, {
    body: JSON.stringify(
      defaultBranch === undefined ? { rootPath } : { defaultBranch, rootPath }
    ),
    headers: { "content-type": "application/json", ...AUTH },
    method: "POST",
  });
  const body = (await response.json()) as {
    project: { id: string };
  };
  // Every project auto-creates its Plan workspace: `<projectId>:plan`.
  return `${body.project.id}:plan`;
};

const fileUrl = (
  baseUrl: string,
  workspaceId: string,
  action: "content" | "diff" | "search" | "tree",
  params: Record<string, string> = {}
): string => {
  const url = new URL(
    `${baseUrl}/workspaces/${encodeURIComponent(workspaceId)}/files/${action}`
  );
  for (const [key, value] of Object.entries(params)) {
    url.searchParams.set(key, value);
  }
  return url.toString();
};

const getJson = async <T>(
  url: string
): Promise<{ status: number; body: T }> => {
  const response = await fetch(url, { headers: AUTH });
  const text = await response.text();
  return {
    body: (text.length === 0 ? null : JSON.parse(text)) as T,
    status: response.status,
  };
};

const writeFiles = (
  root: string,
  files: Record<string, string | Buffer>
): void => {
  for (const [relativePath, content] of Object.entries(files)) {
    const absolute = path.join(root, relativePath);
    fs.mkdirSync(path.dirname(absolute), { recursive: true });
    fs.writeFileSync(absolute, content);
  }
};

describe("workspace file tree", () => {
  it("lists tracked and untracked files with git status flags and folder summaries", async () => {
    const dir = makeTempDir("sakti-files-tree-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "repo");
      fs.mkdirSync(root);
      initRepo(root);
      writeFiles(root, {
        "README.md": "hello\n",
        "gone.txt": "removed\n",
        "src/app.ts": "export const a = 1;\n",
        "src/deep/keep.ts": "export const keep = true;\n",
      });
      git(root, ["add", "."]);
      git(root, ["commit", "-q", "-m", "init"]);

      fs.writeFileSync(
        path.join(root, "src", "app.ts"),
        "export const a = 2;\n"
      );
      fs.rmSync(path.join(root, "gone.txt"));
      fs.writeFileSync(path.join(root, "src", "deep", "fresh.ts"), "new\n");

      const workspaceId = await registerProject(runtime.httpUrl, root);
      const { body, status } = await getJson<WorkspaceFileTreeDto>(
        fileUrl(runtime.httpUrl, workspaceId, "tree")
      );

      expect(status).toBe(200);
      expect(body.isGit).toBe(true);
      expect(body.root).toBe(root);
      expect(body.files.map((file) => [file.path, file.status])).toStrictEqual([
        ["README.md", null],
        ["gone.txt", "D"],
        ["src/app.ts", "M"],
        ["src/deep/fresh.ts", "U"],
        ["src/deep/keep.ts", null],
      ]);
      expect(
        body.folders.map((folder) => [folder.path, folder.changedCount])
      ).toStrictEqual([
        ["src", 2],
        ["src/deep", 1],
      ]);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });

  it("falls back to a bounded walk for non-git folders, skipping build output", async () => {
    const dir = makeTempDir("sakti-files-plain-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "plain");
      writeFiles(root, {
        "AGENTS.md": "# instructions\n",
        "dist/bundle.js": "console.log(1)\n",
        "node_modules/pkg/index.js": "module.exports = 1\n",
        "src/main.ts": "export const main = 1;\n",
      });

      const workspaceId = await registerProject(runtime.httpUrl, root);
      const { body, status } = await getJson<WorkspaceFileTreeDto>(
        fileUrl(runtime.httpUrl, workspaceId, "tree")
      );

      expect(status).toBe(200);
      expect(body.isGit).toBe(false);
      expect(body.files.map((file) => file.path)).toStrictEqual([
        "AGENTS.md",
        "src/main.ts",
      ]);
      expect(body.files.every((file) => file.status === null)).toBe(true);
      expect(body.folders).toStrictEqual([{ changedCount: 0, path: "src" }]);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });

  it("404s for unknown workspaces", async () => {
    const dir = makeTempDir("sakti-files-unknown-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const { status } = await getJson<{ error: string }>(
        fileUrl(runtime.httpUrl, "nope:plan", "tree")
      );
      expect(status).toBe(404);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});

describe("workspace file search", () => {
  it("groups ripgrep matches per file with line and column", async () => {
    const dir = makeTempDir("sakti-files-search-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "search-repo");
      fs.mkdirSync(root);
      initRepo(root);
      writeFiles(root, {
        "alpha.ts": "const needle = 1;\nconst other = 2;\n// needle again\n",
        "beta.ts": "export const unrelated = true;\n",
      });
      git(root, ["add", "."]);
      git(root, ["commit", "-q", "-m", "init"]);

      const workspaceId = await registerProject(runtime.httpUrl, root);
      const { body, status } = await getJson<FileSearchResultDto>(
        fileUrl(runtime.httpUrl, workspaceId, "search", { q: "needle" })
      );

      expect(status).toBe(200);
      expect(body.query).toBe("needle");
      expect(body.truncated).toBe(false);
      expect(body.groups).toHaveLength(1);
      const [group] = body.groups;
      expect(group?.path).toBe("alpha.ts");
      expect(group?.matches).toStrictEqual([
        { column: 7, line: 1, preview: "const needle = 1;" },
        { column: 4, line: 3, preview: "// needle again" },
      ]);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });

  it("returns an empty result for a blank query", async () => {
    const dir = makeTempDir("sakti-files-search-blank-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "blank-repo");
      fs.mkdirSync(root);
      const workspaceId = await registerProject(runtime.httpUrl, root);
      const { body } = await getJson<FileSearchResultDto>(
        fileUrl(runtime.httpUrl, workspaceId, "search", { q: "  " })
      );
      expect(body.groups).toStrictEqual([]);
      expect(body.truncated).toBe(false);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });

  it("falls back to a literal scan when ripgrep is not on PATH", async () => {
    const dir = makeTempDir("sakti-files-search-fallback-");
    const { scope, runtime } = await startTestRuntime(dir);
    const originalPath = process.env["PATH"];
    try {
      const root = path.join(dir, "no-rg-repo");
      fs.mkdirSync(root);
      writeFiles(root, {
        "notes.md": "first line\nthe needle sits here\n",
      });
      const workspaceId = await registerProject(runtime.httpUrl, root);

      process.env["PATH"] = path.join(dir, "empty-path");
      const { body } = await getJson<FileSearchResultDto>(
        fileUrl(runtime.httpUrl, workspaceId, "search", { q: "needle" })
      );

      expect(body.groups).toStrictEqual([
        {
          matches: [{ column: 5, line: 2, preview: "the needle sits here" }],
          path: "notes.md",
        },
      ]);
    } finally {
      process.env["PATH"] = originalPath;
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});

describe("workspace file content", () => {
  it("reads text files and reports binary and oversized files without content", async () => {
    const dir = makeTempDir("sakti-files-content-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "content-repo");
      fs.mkdirSync(root);
      const workspaceId = await registerProject(runtime.httpUrl, root);
      writeFiles(root, {
        "src/app.ts": "line one\nline two\n",
        "binary.dat": Buffer.from([0x00, 0x01, 0x02, 0x00]),
        "huge.txt": "x".repeat(520_000),
      });

      const text = await getJson<FileContentDto>(
        fileUrl(runtime.httpUrl, workspaceId, "content", {
          path: "src/app.ts",
        })
      );
      expect(text.status).toBe(200);
      expect(text.body).toStrictEqual({
        absolutePath: path.join(root, "src/app.ts"),
        binary: false,
        content: "line one\nline two\n",
        lineCount: 2,
        path: "src/app.ts",
        size: 18,
        tooLarge: false,
      });

      const binary = await getJson<FileContentDto>(
        fileUrl(runtime.httpUrl, workspaceId, "content", { path: "binary.dat" })
      );
      expect(binary.status).toBe(200);
      expect(binary.body.binary).toBe(true);
      expect(binary.body.content).toBe("");

      const huge = await getJson<FileContentDto>(
        fileUrl(runtime.httpUrl, workspaceId, "content", { path: "huge.txt" })
      );
      expect(huge.status).toBe(200);
      expect(huge.body.tooLarge).toBe(true);
      expect(huge.body.content).toBe("");

      const missing = await getJson<{ error: string }>(
        fileUrl(runtime.httpUrl, workspaceId, "content", { path: "nope.ts" })
      );
      expect(missing.status).toBe(404);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});

describe("workspace file diff", () => {
  it("diffs the working tree, including untracked files", async () => {
    const dir = makeTempDir("sakti-files-diff-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "diff-repo");
      fs.mkdirSync(root);
      initRepo(root);
      writeFiles(root, { "src/app.ts": "export const a = 1;\n" });
      git(root, ["add", "."]);
      git(root, ["commit", "-q", "-m", "init"]);

      const workspaceId = await registerProject(runtime.httpUrl, root);

      fs.writeFileSync(
        path.join(root, "src", "app.ts"),
        "export const a = 2;\n"
      );
      const modified = await getJson<FileDiffDto>(
        fileUrl(runtime.httpUrl, workspaceId, "diff", {
          path: "src/app.ts",
          scope: "working",
        })
      );
      expect(modified.status).toBe(200);
      expect(modified.body.scope).toBe("working");
      expect(modified.body.baseBranch).toBeNull();
      expect(modified.body.additions).toBe(1);
      expect(modified.body.deletions).toBe(1);
      expect(modified.body.unified).toContain("@@");
      expect(modified.body.unified).toContain("-export const a = 1;");
      expect(modified.body.unified).toContain("+export const a = 2;");

      fs.writeFileSync(
        path.join(root, "brand-new.ts"),
        "export const b = 1;\n"
      );
      const untracked = await getJson<FileDiffDto>(
        fileUrl(runtime.httpUrl, workspaceId, "diff", {
          path: "brand-new.ts",
          scope: "working",
        })
      );
      expect(untracked.body.additions).toBe(1);
      expect(untracked.body.unified).toContain("+export const b = 1;");

      const clean = await getJson<FileDiffDto>(
        fileUrl(runtime.httpUrl, workspaceId, "diff", {
          path: "package.json",
          scope: "working",
        })
      );
      expect(clean.body.unified).toBe("");
      expect(clean.body.additions).toBe(0);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });

  it("diffs <baseBranch>..HEAD on the project's base branch", async () => {
    const dir = makeTempDir("sakti-files-diff-branch-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "branch-repo");
      fs.mkdirSync(root);
      initRepo(root);
      writeFiles(root, { "app.ts": "export const a = 1;\n" });
      git(root, ["add", "."]);
      git(root, ["commit", "-q", "-m", "init"]);
      git(root, ["checkout", "-q", "-b", "feature"]);
      fs.writeFileSync(path.join(root, "app.ts"), "export const a = 2;\n");
      git(root, ["add", "."]);
      git(root, ["commit", "-q", "-m", "feature work"]);

      const workspaceId = await registerProject(runtime.httpUrl, root, "main");
      const { body, status } = await getJson<FileDiffDto>(
        fileUrl(runtime.httpUrl, workspaceId, "diff", {
          path: "app.ts",
          scope: "branch",
        })
      );

      expect(status).toBe(200);
      expect(body.scope).toBe("branch");
      expect(body.baseBranch).toBe("main");
      expect(body.additions).toBe(1);
      expect(body.deletions).toBe(1);
      expect(body.unified).toContain("+export const a = 2;");
      expect(body.unified).toContain("-export const a = 1;");
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});

describe("workspace file path containment", () => {
  it("rejects parent-directory traversal, absolute paths, and symlink escapes", async () => {
    const dir = makeTempDir("sakti-files-escape-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "contained");
      fs.mkdirSync(root);
      fs.writeFileSync(path.join(root, "inside.ts"), "export const ok = 1;\n");
      const secret = path.join(dir, "secret.txt");
      fs.writeFileSync(secret, "top secret\n");
      fs.symlinkSync(dir, path.join(root, "escape-hatch"));

      const workspaceId = await registerProject(runtime.httpUrl, root);

      const traversal = await getJson<{ error: string }>(
        fileUrl(runtime.httpUrl, workspaceId, "content", {
          path: "../secret.txt",
        })
      );
      expect(traversal.status).toBe(403);
      expect(traversal.body.error).toContain("not inside the workspace");

      const absolute = await getJson<{ error: string }>(
        fileUrl(runtime.httpUrl, workspaceId, "content", { path: secret })
      );
      expect(absolute.status).toBe(403);

      const symlinked = await getJson<{ error: string }>(
        fileUrl(runtime.httpUrl, workspaceId, "content", {
          path: "escape-hatch/secret.txt",
        })
      );
      expect(symlinked.status).toBe(403);

      const diffEscape = await getJson<{ error: string }>(
        fileUrl(runtime.httpUrl, workspaceId, "diff", {
          path: "../secret.txt",
          scope: "working",
        })
      );
      expect(diffEscape.status).toBe(403);

      const contained = await getJson<FileContentDto>(
        fileUrl(runtime.httpUrl, workspaceId, "content", {
          path: "./inside.ts",
        })
      );
      expect(contained.status).toBe(200);
      expect(contained.body.path).toBe("inside.ts");
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });

  it("rejects a missing path parameter", async () => {
    const dir = makeTempDir("sakti-files-nopath-");
    const { scope, runtime } = await startTestRuntime(dir);
    try {
      const root = path.join(dir, "no-path");
      fs.mkdirSync(root);
      const workspaceId = await registerProject(runtime.httpUrl, root);
      const { status } = await getJson<{ error: string }>(
        fileUrl(runtime.httpUrl, workspaceId, "content")
      );
      expect(status).toBe(400);
    } finally {
      await Effect.runPromise(Scope.close(scope, Exit.void));
      fs.rmSync(dir, { force: true, recursive: true });
    }
  });
});
