import type { WorkspaceRowDto } from "@sakti-code/server";
import { fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";

import { setActiveProjectId } from "~/domains/project/stores/project-store";
import {
  setActiveWorkspaceId,
  setProjectWorkspaces,
} from "~/domains/workspace/stores/workspace-store";

import { WorkspaceTabs } from "../components/workspace-tabs";
import { closeTab, openTab, resetTabs } from "../stores/tabs-store";

const controlScriptMock = vi.hoisted(() => vi.fn());
const fetchScriptsMock = vi.hoisted(() => vi.fn());
const runMissionActionMock = vi.hoisted(() => vi.fn());

vi.mock(import("~/shared/lib/server-api"), () => ({
  controlScript: (...args: unknown[]) => controlScriptMock(...args),
  fetchWorkspaceScripts: (...args: unknown[]) => fetchScriptsMock(...args),
  runMissionAction: (...args: unknown[]) => runMissionActionMock(...args),
}));

const WS = "sakti-code:plan";

const planRow: WorkspaceRowDto = {
  branch: null,
  id: WS,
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
};

const getTablist = () => screen.getByRole("tablist", { name: "Workspace tabs" });

describe(WorkspaceTabs, () => {
  beforeEach(() => {
    controlScriptMock.mockReset();
    fetchScriptsMock.mockReset();
    runMissionActionMock.mockReset();
    fetchScriptsMock.mockResolvedValue(null);
    resetTabs();
    setProjectWorkspaces("sakti-code", [planRow]);
    setActiveProjectId("sakti-code");
    setActiveWorkspaceId(WS);
    flush();
  });

  it("renders Chat as the first tab with no close button", () => {
    render(() => <WorkspaceTabs />);

    const tablist = getTablist();
    const tabButtons = within(tablist).getAllByRole("tab");

    expect(within(tabButtons[0]).getByText("Chat")).toBeTruthy();
    expect(tabButtons[0].getAttribute("aria-selected")).toBe("true");
    expect(within(tablist).queryByRole("button", { name: "Close Chat" })).toBeNull();
  });

  it("opens a tab via the new tab button and activates it", async () => {
    render(() => <WorkspaceTabs />);

    await fireEvent.click(within(getTablist()).getByRole("button", { name: "New tab" }));

    const tablist = getTablist();
    const tabButtons = within(tablist).getAllByRole("tab");

    expect(tabButtons).toHaveLength(2);
    expect(tabButtons[1].getAttribute("aria-selected")).toBe("true");
    expect(tabButtons[0].getAttribute("aria-selected")).toBe("false");
  });

  it("activates a tab when clicked", async () => {
    openTab("session.ts");
    flush();
    render(() => <WorkspaceTabs />);

    const tablist = getTablist();
    const [chat, session] = within(tablist).getAllByRole("tab");

    await fireEvent.click(chat);
    expect(chat.getAttribute("aria-selected")).toBe("true");
    expect(session.getAttribute("aria-selected")).toBe("false");

    await fireEvent.click(session);
    expect(session.getAttribute("aria-selected")).toBe("true");
    expect(chat.getAttribute("aria-selected")).toBe("false");
  });

  it("closes a tab via its close button and keeps Chat as the sole remaining tab", async () => {
    openTab("session.ts");
    flush();
    render(() => <WorkspaceTabs />);

    await fireEvent.click(within(getTablist()).getByRole("button", { name: "Close session.ts" }));

    const tabButtons = within(getTablist()).getAllByRole("tab");
    expect(tabButtons).toHaveLength(1);
    expect(within(tabButtons[0]).getByText("Chat")).toBeTruthy();
    expect(tabButtons[0].getAttribute("aria-selected")).toBe("true");
  });

  it("closes a tab through the store and reflects it in the tablist", () => {
    openTab("session.ts");
    flush();
    render(() => <WorkspaceTabs />);

    closeTab("tab-1");
    flush();

    expect(within(getTablist()).getAllByRole("tab")).toHaveLength(1);
  });

  it("hides the Run menu when the workspace declares no scripts", async () => {
    render(() => <WorkspaceTabs />);

    await Promise.resolve();
    flush();

    expect(screen.queryByRole("button", { name: /Run scripts/ })).toBeNull();
  });

  it("lists .agents/scripts.json entries and opens a runner tab on launch", async () => {
    fetchScriptsMock.mockResolvedValue({
      scripts: [
        { command: "pnpm dev", name: "server" },
        { command: "pnpm check", name: "check" },
      ],
      states: [{ script: "server", state: "idle" }],
      workspaceId: WS,
    });
    controlScriptMock.mockResolvedValue({ script: "server", state: "running" });

    render(() => <WorkspaceTabs />);

    // refreshScripts resolves after the initial effect flush.
    await waitFor(() => {
      expect(screen.getByRole("button", { name: /Run scripts/ })).toBeTruthy();
    });

    await fireEvent.click(screen.getByRole("button", { name: /Run scripts/ }));

    const menu = screen.getByRole("menu", { name: "Run scripts menu" });
    expect(within(menu).getByText("server")).toBeTruthy();
    expect(within(menu).getByText("check")).toBeTruthy();

    await fireEvent.click(within(menu).getByRole("menuitem", { name: /server/ }));

    // Launching opens the dedicated runner tab and starts the process.
    await waitFor(() => {
      expect(within(getTablist()).getByRole("tab", { name: "server" })).toBeTruthy();
    });
    expect(
      within(getTablist()).getByRole("tab", { name: "server" }).getAttribute("aria-selected"),
    ).toBe("true");
    await waitFor(() => {
      expect(controlScriptMock).toHaveBeenCalledWith(WS, "server", "start");
    });
  });

  it("shows PR-style merge split button in header when Mission is in_review and supports Mark Done / Archive", async () => {
    const missionId = "sakti-code:timeline-divider";
    const inReviewMission: WorkspaceRowDto = {
      baseBranch: "main",
      branch: "sakti/timeline-divider",
      goal: "Ship divider",
      id: missionId,
      kind: "mission",
      name: "Timeline Divider",
      overridesProfile: false,
      pendingApproval: null,
      phase: "review",
      projectId: "sakti-code",
      reviewRound: 1,
      specSummary: "Spec",
      status: "in_review",
      worktreePath: "/tmp/wt",
    };
    setProjectWorkspaces("sakti-code", [planRow, inReviewMission]);
    setActiveWorkspaceId(missionId);
    flush();

    runMissionActionMock.mockResolvedValue({
      conflict: null,
      error: null,
      mission: { ...inReviewMission, phase: "done", status: "done" },
    });

    render(() => <WorkspaceTabs />);

    expect(screen.getByTestId("header-mission-merge")).toBeTruthy();

    await fireEvent.click(screen.getByRole("button", { name: "More merge actions" }));
    const markDoneItem = await screen.findByRole("menuitem", {
      name: "Mark Done",
    });
    await fireEvent.click(markDoneItem);

    await waitFor(() => {
      expect(runMissionActionMock).toHaveBeenCalledWith(missionId, "mark-done", {
        mode: undefined,
      });
    });
    await waitFor(() => {
      expect(screen.getByTestId("header-mission-archive")).toBeTruthy();
    });
  });
});
