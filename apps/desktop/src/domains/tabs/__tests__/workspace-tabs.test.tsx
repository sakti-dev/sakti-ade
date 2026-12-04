import { fireEvent, render, screen, within } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";

import { WorkspaceTabs } from "../components/workspace-tabs";
import { closeTab, openTab, resetTabs } from "../stores/tabs-store";

const getTablist = () =>
  screen.getByRole("tablist", { name: "Workspace tabs" });

describe(WorkspaceTabs, () => {
  beforeEach(() => {
    resetTabs();
    flush();
  });

  it("renders Chat as the first tab with no close button", () => {
    render(() => <WorkspaceTabs />);

    const tablist = getTablist();
    const tabButtons = within(tablist).getAllByRole("tab");

    expect(within(tabButtons[0]).getByText("Chat")).toBeTruthy();
    expect(tabButtons[0].getAttribute("aria-selected")).toBe("true");
    expect(
      within(tablist).queryByRole("button", { name: "Close Chat" })
    ).toBeNull();
  });

  it("opens a tab via the new tab button and activates it", async () => {
    render(() => <WorkspaceTabs />);

    await fireEvent.click(
      within(getTablist()).getByRole("button", { name: "New tab" })
    );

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

    await fireEvent.click(
      within(getTablist()).getByRole("button", { name: "Close session.ts" })
    );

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
});
