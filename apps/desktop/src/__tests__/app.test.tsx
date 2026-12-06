import { fireEvent, render, screen, within } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";

import { App } from "../app";
import { setMemoryMode } from "../domains/settings/stores/settings-store";

describe(App, () => {
  afterEach(() => {
    setMemoryMode("standard");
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

  it("reflects the global memory mode in the Inspector Context view", async () => {
    render(() => <App />);

    await fireEvent.click(
      within(screen.getByLabelText("Inspector")).getByRole("tab", {
        name: "Context",
      })
    );
    const context = screen.getByLabelText("Context");
    expect(within(context).getByLabelText("Standard Memory")).toBeTruthy();

    await fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    await fireEvent.click(
      screen.getByRole("radio", { name: "Observational Memory" })
    );

    expect(within(context).getByLabelText("Observational Memory")).toBeTruthy();
    expect(within(context).getByText("OBSERVATIONS")).toBeTruthy();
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
