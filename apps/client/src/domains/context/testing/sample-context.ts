import type { SampleProjectId } from "~/domains/repository/testing/sample-repositories";

type HistoryItem =
  | { id: string; author: string; time: string; body: string }
  | { id: string; author: "Tool call"; time: string; tool: string; json: object };

export type Reference =
  | { title: string; body: string }
  | { title: string; project: SampleProjectId; path: string };

export type PromptSnapshot = {
  role: string;
  model: string;
  scope: string;
  system: string;
  task: { title: string; body: string };
  history: HistoryItem[] | null;
  references: Reference[] | null;
};

export const captainContext: PromptSnapshot = {
  role: "Captain",
  model: "Pi · GPT-6 Luna",
  scope: "Global",
  system:
    "You are Sakti’s Captain. Help the user clarify goals, explore relevant Projects, and prepare a Mission brief when the scope is clear.",
  task: {
    title: "Project scope",
    body: "Plan a sign-in rollout across API and Desktop. Keep email sign-in available.",
  },
  history: [
    { id: "request", author: "You", time: "10:30", body: "Help me plan a staged sign-in rollout." },
    {
      id: "projects",
      author: "Tool call",
      time: "10:31",
      tool: "list_projects",
      json: { arguments: {}, result: { projects: ["API", "Desktop"] } },
    },
    {
      id: "reply",
      author: "Captain",
      time: "10:32",
      body: "I’ll plan the API callback and Desktop entry point together so they share one contract.",
    },
  ],
  references: [],
};

export const missionContext: PromptSnapshot = {
  role: "Leader",
  model: "Pi · GPT-6 Luna",
  scope: "API · Desktop",
  system:
    "You are a Sakti Mission Leader. Coordinate work within the approved scope, keep dependencies visible, and report verification and blockers.",
  task: {
    title: "Task instructions",
    body: "Gate company sign-in behind sso_enabled. Keep email sign-in available and reject expired or reused callback state.",
  },
  history: [
    {
      id: "request",
      author: "You",
      time: "10:32",
      body: "Can we keep email sign-in available while we roll out SSO?",
    },
    {
      id: "read",
      author: "Tool call",
      time: "10:33",
      tool: "read_file",
      json: {
        arguments: { project: "Desktop", path: "src/views/SignIn.tsx" },
        result: { content: "{flags.sso_enabled && <CompanySignIn />}\n<EmailForm />" },
      },
    },
    {
      id: "reply",
      author: "Leader",
      time: "10:38",
      body: "Email sign-in stays available. API and Desktop share the callback contract. The end-to-end test runs next.",
    },
  ],
  references: [
    {
      title: "Acceptance criteria",
      body: "Show company sign-in only when sso_enabled is on. Keep email sign-in available. Verify sign-in from Desktop through the API and back.",
    },
    {
      title: "SSO contract",
      body: "Desktop opens the system browser with a fresh state value. The API validates that state before exchanging the one-time code.",
    },
    { title: "API / src/auth/callback.ts", project: "api", path: "src/auth/callback.ts" },
  ],
};
