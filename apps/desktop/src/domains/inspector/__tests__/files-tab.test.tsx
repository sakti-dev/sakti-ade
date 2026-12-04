import { fireEvent, render, screen, within } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";

import { WorkspaceTabs } from "~/domains/tabs/components/workspace-tabs";
import { resetTabs } from "~/domains/tabs/stores/tabs-store";

import { FilesPane } from "../components/files-pane";

describe(FilesPane, () => {
  afterEach(() => {
    resetTabs();
    flush();
  });

  it("opens a closable tab in the workspace tablist when a file is clicked", async () => {
    render(() => (
      <>
        <FilesPane />
        <WorkspaceTabs />
      </>
    ));

    await fireEvent.click(screen.getByRole("button", { name: "PRODUCT.md" }));
    flush();

    const tablist = screen.getByRole("tablist", { name: "Workspace tabs" });
    const tabs = within(tablist).getAllByRole("tab");
    expect(tabs).toHaveLength(2);

    const [, fileTab] = within(tablist).getAllByRole("tab");
    expect(fileTab.getAttribute("aria-selected")).toBe("true");
    expect(within(fileTab).getByText("PRODUCT.md")).toBeTruthy();
    expect(fileTab.getAttribute("aria-selected")).toBe("true");
    expect(
      within(tablist).getByRole("button", { name: "Close PRODUCT.md" })
    ).toBeTruthy();
  });

  it("focuses the existing tab instead of duplicating when the file is clicked again", async () => {
    render(() => (
      <>
        <FilesPane />
        <WorkspaceTabs />
      </>
    ));

    await fireEvent.click(screen.getByRole("button", { name: "PRODUCT.md" }));
    flush();
    await fireEvent.click(screen.getByRole("tab", { name: "Chat" }));
    flush();
    expect(
      screen
        .getByRole("tab", { name: "PRODUCT.md" })
        .getAttribute("aria-selected")
    ).toBe("false");

    await fireEvent.click(screen.getByRole("button", { name: "PRODUCT.md" }));
    flush();
    expect(
      within(screen.getByRole("tablist")).getAllByRole("tab")
    ).toHaveLength(2);
    expect(
      screen
        .getByRole("tab", { name: "PRODUCT.md" })
        .getAttribute("aria-selected")
    ).toBe("true");
  });

  it("closes the file tab and falls back to the Chat tab", async () => {
    render(() => (
      <>
        <FilesPane />
        <WorkspaceTabs />
      </>
    ));

    await fireEvent.click(screen.getByRole("button", { name: "PRODUCT.md" }));
    flush();
    await fireEvent.click(
      screen.getByRole("button", { name: "Close PRODUCT.md" })
    );
    flush();

    const tablist = screen.getByRole("tablist", { name: "Workspace tabs" });
    expect(within(tablist).getAllByRole("tab")).toHaveLength(1);
    expect(
      within(tablist)
        .getByRole("tab", { name: "Chat" })
        .getAttribute("aria-selected")
    ).toBe("true");
  });
});
