import type { OnboardingStatusDto } from "@sakti-code/server";
import { createSignal } from "solid-js";

import { fetchOnboardingStatus } from "~/shared/lib/server-api";

const [onboardingByWorkspace, setOnboardingByWorkspace] = createSignal<
  Record<string, OnboardingStatusDto>
>({});

export const onboardingFor = (
  workspaceId: string
): OnboardingStatusDto | undefined => onboardingByWorkspace()[workspaceId];

export const refreshOnboarding = async (workspaceId: string): Promise<void> => {
  if (workspaceId.length === 0) {
    return;
  }
  const status = await fetchOnboardingStatus(workspaceId);
  if (!status) {
    return;
  }
  setOnboardingByWorkspace((prev) => ({ ...prev, [workspaceId]: status }));
};

export const resetOnboarding = (): void => {
  setOnboardingByWorkspace({});
};

/**
 * v1 onboarding is incomplete when the project folder lacks a git commit,
 * AGENTS.md, or `.agents/scripts.json`.
 */
export const needsOnboarding = (status: OnboardingStatusDto): boolean =>
  !status.hasGitCommit || !status.hasAgentsMd || !status.hasAgentsScripts;

export { onboardingByWorkspace, setOnboardingByWorkspace };
