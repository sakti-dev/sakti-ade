export type SampleFile = { path: string; source: string; modified?: boolean };

export const repositories = {
  api: {
    name: "API",
    files: [
      {
        path: "src/auth/callback.ts",
        modified: true,
        source: [
          'import { exchangeCode } from "./session";',
          "",
          "export async function callback(code: string, state: string) {",
          "  const session = await exchangeCode(code, state);",
          "  return { status: 200, session };",
          "}",
        ].join("\n"),
      },
      {
        path: "src/auth/session.ts",
        modified: true,
        source: [
          "export async function exchangeCode(code: string, state: string) {",
          "  await verifyState(state);",
          "  return issueSession(code);",
          "}",
        ].join("\n"),
      },
      {
        path: "src/routes/health.ts",
        source: 'export const health = () => ({ status: "ok" });',
      },
      {
        path: "tests/sso.test.ts",
        modified: true,
        source: 'test("creates a session after the callback", verifySignIn);',
      },
      { path: "package.json", source: '{\n  "name": "sample-api",\n  "private": true\n}' },
      { path: "README.md", source: "# Sample API\n\nHandles sign-in and session creation." },
    ] satisfies SampleFile[],
  },
  desktop: {
    name: "Desktop",
    files: [
      {
        path: "src/views/SignIn.tsx",
        modified: true,
        source: [
          "export function SignIn() {",
          "  return (",
          "    <View>",
          "      <CompanySignIn />",
          "      <EmailForm />",
          "    </View>",
          "  );",
          "}",
        ].join("\n"),
      },
      {
        path: "src/views/Home.tsx",
        source: "export const Home = () => <Text>Welcome back</Text>;",
      },
      {
        path: "src/auth/browser.ts",
        modified: true,
        source: "export const signIn = () => openBrowser(authorizationUrl());",
      },
      { path: "package.json", source: '{\n  "name": "sample-desktop",\n  "private": true\n}' },
      { path: "README.md", source: "# Sample Desktop\n\nOpens sign-in in the system browser." },
    ] satisfies SampleFile[],
  },
};

export type SampleProjectId = keyof typeof repositories;
export const projectIds = ["api", "desktop"] as const;
