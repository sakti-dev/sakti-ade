import type { OnboardingStatusDto } from "@sakti-code/server";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import {
  resetWorkspaces,
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";

import {
  ONBOARDING_PROMPT,
  OnboardingBanner,
} from "../components/onboarding-banner";
import {
  resetOnboarding,
  setOnboardingByWorkspace,
} from "../stores/onboarding-store";

const sendMock = vi.hoisted(() => vi.fn());

vi.mock("~/domains/chat/stores/chat-store", () => ({
  sendMessage: (...args: unknown[]) => sendMock(...args),
}));

const WORKSPACE = "sakti-code:plan";

const status = (
  partial: Partial<OnboardingStatusDto>
): OnboardingStatusDto => ({
  hasAgentsMd: false,
  hasAgentsScripts: false,
  hasGitCommit: false,
  scripts: [],
  ...partial,
});

describe(OnboardingBanner, () => {
  beforeEach(() => {
    sendMock.mockClear();
    resetOnboarding();
    resetWorkspaces();
    setProjectWorkspaces("sakti-code", [
      {
        branch: null,
        id: WORKSPACE,
        kind: "plan",
        baseBranch: null,
        goal: null,
        overridesProfile: false,
        pendingApproval: null,
        phase: "done",
        reviewRound: 0,
        specSummary: null,
        name: "Plan",
        projectId: "sakti-code",
        status: "todo",
        worktreePath: "/tmp/sakti",
      },
    ]);
    setActiveProjectId("sakti-code");
    setActiveWorkspaceId(WORKSPACE);
    flush();
  });

  it("shows for a Plan workspace missing git, AGENTS.md, and .agents/scripts.json", () => {
    setOnboardingByWorkspace({
      [WORKSPACE]: status({}),
    });

    render(() => <OnboardingBanner />);

    const banner = screen.getByRole("region", { name: "Project onboarding" });
    expect(banner.textContent).toContain("AGENTS.md");
    expect(banner.textContent).toContain(".agents/scripts.json");
    expect(screen.getByRole("button", { name: "Run onboarding" })).toBeTruthy();
  });

  it("lists each missing artifact", () => {
    setOnboardingByWorkspace({
      [WORKSPACE]: status({ hasGitCommit: true }),
    });

    render(() => <OnboardingBanner />);

    const banner = screen.getByRole("region", { name: "Project onboarding" });
    expect(banner.textContent).toContain("AGENTS.md");
    expect(banner.textContent).not.toContain("git commit");
  });

  it("stays hidden when onboarding is complete", () => {
    setOnboardingByWorkspace({
      [WORKSPACE]: status({
        hasAgentsMd: true,
        hasAgentsScripts: true,
        hasGitCommit: true,
      }),
    });

    render(() => <OnboardingBanner />);

    expect(
      screen.queryByRole("region", { name: "Project onboarding" })
    ).toBeNull();
  });

  it("stays hidden while no onboarding status has been fetched", () => {
    render(() => <OnboardingBanner />);

    expect(
      screen.queryByRole("region", { name: "Project onboarding" })
    ).toBeNull();
  });

  it("dispatches the onboarding prompt to the Plan chat on click", async () => {
    setOnboardingByWorkspace({ [WORKSPACE]: status({}) });

    render(() => <OnboardingBanner />);

    await fireEvent.click(
      screen.getByRole("button", { name: "Run onboarding" })
    );

    expect(sendMock).toHaveBeenCalledWith(ONBOARDING_PROMPT);
    expect(ONBOARDING_PROMPT).toContain("git init");
    expect(ONBOARDING_PROMPT).toContain("AGENTS.md");
    expect(ONBOARDING_PROMPT).toContain(".agents/scripts.json");
  });
});
