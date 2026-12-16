import { repositories, type SampleProjectId } from "./sample-repositories";

export type Change = {
  path: string;
  stage: "staged" | "unstaged";
  status: "M" | "A";
  patch: string;
};

function fixture(
  project: SampleProjectId,
  path: string,
  stage: Change["stage"],
  before: string | null,
): Change {
  const source = repositories[project].files.find((file) => file.path === path)!.source;
  const oldLines = before?.split("\n") ?? [];
  const newLines = source.split("\n");
  const start = oldLines.length ? 1 : 0;
  const range = `-${start},${oldLines.length} +1,${newLines.length}`;
  return {
    path,
    stage,
    status: before === null ? "A" : "M",
    patch: [
      `diff --git a/${path} b/${path}`,
      ...(before === null ? ["new file mode 100644"] : []),
      before === null ? "--- /dev/null" : "--- a/" + path,
      "+++ b/" + path,
      `@@ ${range} @@ ${range}`,
      ...oldLines.map((line) => "-" + line),
      ...newLines.map((line) => "+" + line),
      "",
    ].join("\n"),
  };
}

export const changes: Record<SampleProjectId, readonly Change[]> = {
  api: [
    fixture("api", "src/auth/session.ts", "staged", "export const exchangeCode = issueSession;"),
    fixture(
      "api",
      "src/auth/callback.ts",
      "unstaged",
      "export const callback = () => ({ status: 501 });",
    ),
    fixture("api", "tests/sso.test.ts", "unstaged", null),
  ],
  desktop: [
    fixture(
      "desktop",
      "src/views/SignIn.tsx",
      "unstaged",
      "export const SignIn = () => <EmailForm />;",
    ),
    fixture(
      "desktop",
      "src/auth/browser.ts",
      "unstaged",
      "export const signIn = () => openBrowser(loginUrl());",
    ),
  ],
};
