import { FiAlertTriangle } from "solid-icons/fi";
import { createEffect, createMemo, Show } from "solid-js";

import { sendMessage } from "~/domains/chat/stores/chat-store";
import { activeContextKey, activeWorkspace } from "~/domains/workspace/stores/workspace-store";
import { cn } from "~/shared/lib/cn";

import { needsOnboarding, onboardingFor, refreshOnboarding } from "../stores/onboarding-store";

export const ONBOARDING_PROMPT = [
  "Onboard this project for Sakti Code:",
  "1. If the folder is not a git repository yet, run `git init` and create an initial commit.",
  "2. Author an AGENTS.md describing the project, its conventions, and how to build/test/lint it.",
  "3. Scaffold `.agents/scripts.json` declaring the project's named run scripts (for example `dev`, `check`, `test`) mapped to their shell commands.",
  "4. Inspect available skills in `.agents/skills/` and installed global skill folders, ask which skills/packs the user prefers per phase (Plan, Specify, Build, Verify), and record that phase skill mapping in `AGENTS.md`.",
  "Do not change any other files.",
].join("\n");

const missingLabels = (status: {
  hasAgentsMd: boolean;
  hasGitCommit: boolean;
  hasAgentsScripts: boolean;
}): string => {
  const missing: string[] = [];
  if (!status.hasGitCommit) {
    missing.push("a git commit");
  }
  if (!status.hasAgentsMd) {
    missing.push("AGENTS.md");
  }
  if (!status.hasAgentsScripts) {
    missing.push(".agents/scripts.json");
  }
  return missing.join(", ");
};

/**
 * Non-blocking onboarding banner for Plan workspaces whose folder is missing
 * git commits / AGENTS.md / `.agents/scripts.json`. Running it dispatches an onboarding
 * prompt to the Plan chat.
 */
export const OnboardingBanner = () => {
  const workspaceId = createMemo(() => activeContextKey());

  // Re-check when the Plan workspace changes; the WS turn-end hook in
  // runtime-sync re-checks after agent turns that may have onboarded it.
  createEffect(
    () => ({
      isPlan: activeWorkspace().type === "plan",
      workspaceId: workspaceId(),
    }),
    (deps) => {
      if (deps.isPlan && deps.workspaceId.length > 0) {
        void refreshOnboarding(deps.workspaceId);
      }
    },
  );

  const status = createMemo(() => onboardingFor(workspaceId()));
  const missing = createMemo(() => {
    const current = status();
    return current === undefined ? "" : missingLabels(current);
  });
  const show = () => {
    const current = status();
    return activeWorkspace().type === "plan" && current !== undefined && needsOnboarding(current);
  };

  return (
    <Show when={show()}>
      <section
        aria-label="Project onboarding"
        class="border-warning/40 bg-warning/10 text-foreground mx-3 mt-2 flex items-center gap-3 rounded-lg border px-3 py-2"
      >
        <span aria-hidden="true" class="text-warning shrink-0">
          <FiAlertTriangle size={14} />
        </span>
        <p class="text-muted-foreground min-w-0 flex-1 text-xs leading-relaxed">
          This project is missing <span class="text-foreground font-medium">{missing()}</span>. Run
          onboarding to set up git, AGENTS.md, and project scripts.
        </p>
        <button
          class={cn(
            "border-input bg-secondary shrink-0 rounded-md border px-2.5 py-1",
            "text-foreground hover:bg-accent text-xs font-medium transition-colors",
          )}
          onClick={() => sendMessage(ONBOARDING_PROMPT)}
          type="button"
        >
          Run onboarding
        </button>
      </section>
    </Show>
  );
};
