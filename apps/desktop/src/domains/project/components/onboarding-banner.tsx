import type { OnboardingStatusDto } from "@sakti-code/server";
import { FiTerminal } from "solid-icons/fi";
import { createEffect, createMemo, createSignal, flush, Show } from "solid-js";

import {
  activeContextKey,
  activeWorkspace,
  isMissionActionPending,
  missions,
  startOnboardingMission,
} from "~/domains/workspace/stores/workspace-store";
import { cn } from "~/shared/lib/cn";

import { needsOnboarding, onboardingFor, refreshOnboarding } from "../stores/onboarding-store";

const secondaryButtonClass = cn(
  "border-border text-muted-foreground hover:bg-accent hover:text-foreground inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-60",
);

const primaryButtonClass = cn(
  "border-primary bg-primary hover:not-disabled:bg-primary/90 inline-flex cursor-pointer items-center gap-1.5 rounded-md border px-2.5 py-1 text-xs font-medium text-white transition-colors disabled:cursor-not-allowed disabled:opacity-60",
);

interface MissingArtifact {
  readonly label: string;
  readonly summary: string;
}

const missingArtifacts = (status: OnboardingStatusDto): readonly MissingArtifact[] => [
  ...(status.hasGitCommit ? [] : [{ label: "git commit", summary: "a git commit" }]),
  ...(status.hasAgentsMd ? [] : [{ label: "AGENTS.md", summary: "AGENTS.md" }]),
  ...(status.hasAgentsScripts
    ? []
    : [{ label: ".agents/scripts.json", summary: ".agents/scripts.json" }]),
];

const [dismissedByWorkspace, setDismissedByWorkspace] = createSignal<Record<string, boolean>>({});

const isDismissed = (workspaceId: string): boolean => dismissedByWorkspace()[workspaceId] === true;

const dismissOnboardingCard = (workspaceId: string): void => {
  flush(() => {
    setDismissedByWorkspace((prev) => ({ ...prev, [workspaceId]: true }));
  });
};

/** Clears local dismissals (test isolation; the card never resurfaces on its own). */
export const resetOnboardingDismissals = (): void => {
  flush(() => {
    setDismissedByWorkspace({});
  });
};

const hasActiveOnboardingMission = (): boolean =>
  missions().some(
    (mission) => mission.workflow === "onboarding" && mission.status !== "done",
  );

/**
 * Docked onboarding card above the Plan composer for folders missing a git
 * commit, `AGENTS.md`, or `.agents/scripts.json`. Running it creates (or
 * re-focuses) the project's Onboarding Mission and switches into it.
 */
export const OnboardingCard = () => {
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
  const missing = createMemo<readonly MissingArtifact[]>(() => {
    const current = status();
    return current === undefined ? [] : missingArtifacts(current);
  });
  const show = () => {
    const current = status();
    return (
      activeWorkspace().type === "plan" &&
      current !== undefined &&
      needsOnboarding(current) &&
      !isDismissed(workspaceId()) &&
      !hasActiveOnboardingMission()
    );
  };

  return (
    <Show when={show()}>
      <div class="px-6 pt-2" data-workspace-id={workspaceId()}>
        <div class="mx-auto max-w-[720px]">
          <section
            aria-label="Project onboarding"
            class="border-border bg-card flex flex-col gap-2.5 rounded-lg border px-3.5 py-3"
            data-testid="onboarding-card"
          >
            <div class="flex items-center gap-2">
              <span class="bg-primary/15 text-primary inline-flex h-5 w-5 shrink-0 items-center justify-center rounded">
                <FiTerminal aria-hidden="true" size={12} />
              </span>
              <span class="text-foreground min-w-0 truncate text-xs font-semibold">
                Project onboarding
              </span>
              <span class="text-muted-foreground text-[11px]">Workspace setup</span>
              <span class="border-border bg-secondary text-muted-foreground ml-auto truncate rounded border px-1.5 py-0.5 font-mono text-[10.5px]">
                {missing().map((artifact) => artifact.label).join(" · ")}
              </span>
            </div>
            <p class="text-muted-foreground line-clamp-2 min-w-0 flex-1 text-xs leading-relaxed">
              Launch an Onboarding Mission on this project root to scan the repository and installed
              skills, pick workflow skills per phase, and set up AGENTS.md and .agents/scripts.json.
            </p>
            <div class="border-border/70 flex flex-wrap items-center justify-between gap-2 border-t pt-2">
              <span class="text-muted-foreground text-[11px]">
                Missing {missing().map((artifact) => artifact.summary).join(", ")}
              </span>
              <div class="flex items-center gap-1.5">
                <button
                  class={secondaryButtonClass}
                  onClick={() => dismissOnboardingCard(workspaceId())}
                  type="button"
                >
                  Dismiss
                </button>
                <button
                  class={primaryButtonClass}
                  disabled={isMissionActionPending(workspaceId())}
                  onClick={() => void startOnboardingMission(workspaceId())}
                  type="button"
                >
                  Run onboarding
                </button>
              </div>
            </div>
          </section>
        </div>
      </div>
    </Show>
  );
};

/** Backwards-compatible alias for the pre-docked banner export. */
export const OnboardingBanner = OnboardingCard;
