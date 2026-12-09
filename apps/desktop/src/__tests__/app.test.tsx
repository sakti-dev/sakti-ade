import type { WorkspaceRowDto } from "@sakti-code/server";
import { fireEvent, render, screen, within } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { App } from "../app";
import { setProjects } from "../domains/project/stores/project-store";
import { setMemoryMode } from "../domains/settings/stores/settings-store";
import { setProjectWorkspaces } from "../domains/workspace/stores/workspace-store";

const planRow = (
  projectId: string,
  name: string,
  path: string
): WorkspaceRowDto => ({
  branch: null,
  id: `${projectId}:plan`,
  kind: "plan",
  baseBranch: null,
  goal: null,
  overridesProfile: false,
  pendingApproval: null,
  phase: "done",
  verifyRound: 0,
  specSummary: null,
  name: "Plan",
  projectId,
  status: "todo",
  worktreePath: path,
});

/** Server-synced seed: projects arrive from GET /projects in the real app. */
const seedProjects = (): void => {
  flush(() => {
    setProjects([
      {
        defaultBranch: null,
        id: "sakti-code",
        initials: "SC",
        name: "sakti-code-new",
        path: "~/CODE/sakti-code-new",
      },
      {
        defaultBranch: null,
        id: "api-gateway",
        initials: "AG",
        name: "api-gateway",
        path: "~/CODE/api-gateway",
      },
    ]);
    setProjectWorkspaces("sakti-code", [
      planRow("sakti-code", "sakti-code-new", "~/CODE/sakti-code-new"),
    ]);
    setProjectWorkspaces("api-gateway", [
      planRow("api-gateway", "api-gateway", "~/CODE/api-gateway"),
    ]);
  });
};

describe(App, () => {
  beforeEach(() => {
    seedProjects();
  });

  afterEach(() => {
    setMemoryMode("standard");
    window.location.hash = "";
    flush();
  });

  it("renders the 3-pane layout with the Chat view on load", () => {
    render(() => <App />);

    expect(screen.getByRole("log", { name: "Chat" })).toBeTruthy();
    expect(screen.getByRole("textbox", { name: "Chat input" })).toBeTruthy();
    expect(screen.getByRole("complementary", { name: "Sidebar" })).toBeTruthy();
    expect(screen.getByRole("main")).toBeTruthy();
    expect(
      screen.getByRole("complementary", { name: "Inspector" })
    ).toBeTruthy();
  });

  it("collapses and expands the left sidebar via its panel toggle", async () => {
    render(() => <App />);

    const leftToggle = screen.getByRole("button", {
      name: "Toggle left sidebar",
    });

    expect(leftToggle.getAttribute("aria-expanded")).toBe("true");

    await fireEvent.click(leftToggle);
    expect(screen.queryByRole("complementary", { name: "Sidebar" })).toBeNull();
    expect(leftToggle.getAttribute("aria-expanded")).toBe("false");

    await fireEvent.click(leftToggle);
    expect(screen.getByRole("complementary", { name: "Sidebar" })).toBeTruthy();
    expect(leftToggle.getAttribute("aria-expanded")).toBe("true");
  });

  it("collapses and expands the right inspector via its panel toggle", async () => {
    render(() => <App />);

    const rightToggle = screen.getByRole("button", {
      name: "Toggle right inspector",
    });

    expect(rightToggle.getAttribute("aria-expanded")).toBe("true");

    await fireEvent.click(rightToggle);
    expect(
      screen.queryByRole("complementary", { name: "Inspector" })
    ).toBeNull();
    expect(rightToggle.getAttribute("aria-expanded")).toBe("false");

    await fireEvent.click(rightToggle);
    expect(
      screen.getByRole("complementary", { name: "Inspector" })
    ).toBeTruthy();
    expect(rightToggle.getAttribute("aria-expanded")).toBe("true");
  });

  it("displays registered projects in the bottom dock and switches the active project", async () => {
    render(() => <App />);

    expect(screen.getByRole("navigation", { name: "Projects" })).toBeTruthy();

    const saktiBtn = screen.getByRole("button", { name: "sakti-code-new" });
    const apiBtn = screen.getByRole("button", { name: "api-gateway" });

    expect(saktiBtn.getAttribute("aria-pressed")).toBe("true");
    expect(apiBtn.getAttribute("aria-pressed")).toBe("false");

    await fireEvent.click(apiBtn);
    expect(apiBtn.getAttribute("aria-pressed")).toBe("true");
    expect(saktiBtn.getAttribute("aria-pressed")).toBe("false");
  });

  it("keeps the Inspector Context on Standard Memory", async () => {
    render(() => <App />);

    await fireEvent.click(
      within(screen.getByLabelText("Inspector")).getByRole("tab", {
        name: "Context",
      })
    );
    const context = screen.getByLabelText("Context");
    expect(within(context).getByLabelText("Standard Memory")).toBeTruthy();
    expect(within(context).queryByLabelText("Observational Memory")).toBeNull();
  });

  it("navigates the top-right settings gear to the #/settings page and back", async () => {
    render(() => <App />);

    await fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    flush();

    // Dedicated page, not the old 240px popover.
    expect(screen.getByRole("tab", { name: "General" })).toBeTruthy();
    expect(screen.getByRole("tab", { name: "Profiles" })).toBeTruthy();
    expect(screen.getByRole("tab", { name: "Providers" })).toBeTruthy();
    expect(window.location.hash).toBe("#/settings");

    await fireEvent.click(
      screen.getByRole("button", { name: "Back to Workspace" })
    );
    flush();
    expect(screen.getByRole("log", { name: "Chat" })).toBeTruthy();
    expect(window.location.hash).toBe("#/");
  });

  it("returns to the workspace from #/settings on Escape", async () => {
    render(() => <App />);

    await fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    flush();
    expect(screen.getByRole("tab", { name: "Profiles" })).toBeTruthy();

    fireEvent.keyDown(window, { key: "Escape" });
    flush();

    expect(screen.getByRole("log", { name: "Chat" })).toBeTruthy();
    expect(window.location.hash).toBe("#/");
  });

  it("renders TopRightQueues and ActivePermissionBanner when a permission is enqueued after mount", async () => {
    const { enqueuePermission, resetNotificationQueues } =
      await import("../domains/chat/stores/notification-queue-store");
    resetNotificationQueues();
    render(() => <App />);

    enqueuePermission({
      approveOptionId: "allow_once",
      denyOptionId: "reject_once",
      id: "perm-app-1",
      missionName: "sakti-code:plan",
      title: "bash: ls /repo",
      toolCallId: "tc-app-1",
      workspaceId: "sakti-code:plan",
    });

    expect(screen.getAllByText("bash: ls /repo").length).toBeGreaterThanOrEqual(
      1
    );
    expect(
      screen.getAllByRole("button", { name: "Approve" }).length
    ).toBeGreaterThanOrEqual(1);
    resetNotificationQueues();
  });
});
