import type { OnboardingStatusDto, WorkspaceRowDto } from "@sakti-code/server";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import {
  activeWorkspaceId,
  resetWorkspaces,
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";

import {
  OnboardingBanner,
  OnboardingCard,
  resetOnboardingDismissals,
} from "../components/onboarding-banner";
import { resetOnboarding, setOnboardingByWorkspace } from "../stores/onboarding-store";

const runMissionActionMock = vi.hoisted(() => vi.fn());
const fetchOnboardingStatusMock = vi.hoisted(() => vi.fn());

vi.mock(import("~/shared/lib/server-api"), () => ({
  fetchOnboardingStatus: (...args: unknown[]) => fetchOnboardingStatusMock(...args),
  runMissionAction: (...args: unknown[]) => runMissionActionMock(...args),
}));

const PROJECT = "sakti-code";
const WORKSPACE = `${PROJECT}:plan`;
const ONBOARDING_MISSION = `${PROJECT}:project-onboarding`;

const status = (partial: Partial<OnboardingStatusDto>): OnboardingStatusDto => ({
  hasAgentsMd: false,
  hasAgentsScripts: false,
  hasGitCommit: false,
  scripts: [],
  ...partial,
});

const planRow: WorkspaceRowDto = {
  baseBranch: null,
  branch: null,
  goal: null,
  id: WORKSPACE,
  kind: "plan",
  name: "Plan",
  overridesProfile: false,
  pendingApproval: null,
  phase: "done",
  projectId: PROJECT,
  verifyRound: 0,
  specSummary: null,
  status: "todo",
  worktreePath: "/tmp/sakti",
};

const onboardingRow = (overrides: Partial<WorkspaceRowDto> = {}): WorkspaceRowDto => ({
  baseBranch: "main",
  branch: "main",
  goal: "Set up git, AGENTS.md, .agents/scripts.json, and workflow skill preferences.",
  id: ONBOARDING_MISSION,
  kind: "mission",
  name: "Project Onboarding",
  overridesProfile: false,
  pendingApproval: null,
  phase: "onboarding",
  projectId: PROJECT,
  verifyRound: 0,
  specSummary: null,
  status: "in_progress",
  workflow: "onboarding",
  worktreePath: null,
  ...overrides,
});

describe(OnboardingCard, () => {
  beforeEach(() => {
    runMissionActionMock.mockReset();
    runMissionActionMock.mockResolvedValue({ conflict: null, error: null, mission: null });
    fetchOnboardingStatusMock.mockReset();
    fetchOnboardingStatusMock.mockResolvedValue(null);
    resetOnboarding();
    resetOnboardingDismissals();
    resetWorkspaces();
    setProjectWorkspaces(PROJECT, [planRow]);
    setActiveProjectId(PROJECT);
    setActiveWorkspaceId(WORKSPACE);
    flush();
  });

  it("renders the docked ApproveMissionCard-styled card listing missing artifacts", () => {
    setOnboardingByWorkspace({ [WORKSPACE]: status({}) });

    render(() => <OnboardingCard />);

    const card = screen.getByRole("region", { name: "Project onboarding" });
    expect(card.getAttribute("data-testid")).toBe("onboarding-card");
    expect(card.className).toContain("bg-card");
    expect(card.className).toContain("rounded-lg");
    expect(card.className).toContain("border-border");
    expect(card.textContent).toContain("Project onboarding");
    expect(card.textContent).toContain("Workspace setup");
    expect(card.textContent).toContain("git commit");
    expect(card.textContent).toContain("AGENTS.md");
    expect(card.textContent).toContain(".agents/scripts.json");
    expect(screen.getByRole("button", { name: "Dismiss" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Run onboarding" })).toBeTruthy();
  });

  it("lists only the artifacts that are actually missing", () => {
    setOnboardingByWorkspace({ [WORKSPACE]: status({ hasGitCommit: true }) });

    render(() => <OnboardingCard />);

    const card = screen.getByRole("region", { name: "Project onboarding" });
    expect(card.textContent).toContain("AGENTS.md");
    expect(card.textContent).not.toContain("git commit");
  });

  it("hides the card after Dismiss for that workspace", async () => {
    setOnboardingByWorkspace({ [WORKSPACE]: status({}) });

    render(() => <OnboardingCard />);
    await fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));

    expect(screen.queryByRole("region", { name: "Project onboarding" })).toBeNull();
  });

  it("runs start-onboarding on the Plan workspace and switches into the created Mission", async () => {
    setOnboardingByWorkspace({ [WORKSPACE]: status({}) });
    runMissionActionMock.mockResolvedValue({
      conflict: null,
      error: null,
      mission: onboardingRow(),
    });

    render(() => <OnboardingCard />);
    await fireEvent.click(screen.getByRole("button", { name: "Run onboarding" }));
    await flush();

    expect(runMissionActionMock).toHaveBeenCalledTimes(1);
    const [workspaceId, route] = runMissionActionMock.mock.calls[0] ?? [];
    expect(workspaceId).toBe(WORKSPACE);
    expect(route).toBe("start-onboarding");
    expect(activeWorkspaceId()).toBe(ONBOARDING_MISSION);
  });

  it("stays hidden while an unarchived Onboarding Mission already exists", () => {
    setProjectWorkspaces(PROJECT, [planRow, onboardingRow()]);
    setOnboardingByWorkspace({ [WORKSPACE]: status({}) });
    flush();

    render(() => <OnboardingCard />);

    expect(screen.queryByRole("region", { name: "Project onboarding" })).toBeNull();
  });

  it("stays hidden on a Mission workspace", () => {
    setProjectWorkspaces(PROJECT, [
      planRow,
      onboardingRow({ id: `${PROJECT}:other`, name: "Other", phase: "build", workflow: "full" }),
    ]);
    setActiveWorkspaceId(`${PROJECT}:other`);
    setOnboardingByWorkspace({ [WORKSPACE]: status({}) });
    flush();

    render(() => <OnboardingCard />);

    expect(screen.queryByRole("region", { name: "Project onboarding" })).toBeNull();
  });

  it("stays hidden when onboarding is complete", () => {
    setOnboardingByWorkspace({
      [WORKSPACE]: status({ hasAgentsMd: true, hasAgentsScripts: true, hasGitCommit: true }),
    });

    render(() => <OnboardingCard />);

    expect(screen.queryByRole("region", { name: "Project onboarding" })).toBeNull();
  });

  it("stays hidden while no onboarding status has been fetched", () => {
    render(() => <OnboardingCard />);

    expect(screen.queryByRole("region", { name: "Project onboarding" })).toBeNull();
  });

  it("keeps the OnboardingBanner alias for older imports", () => {
    expect(OnboardingBanner).toBe(OnboardingCard);
  });
});
