import { fireEvent, render, screen, within } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";

import { setMemoryMode } from "~/domains/settings/stores/settings-store";

import { Inspector } from "../components/inspector";
import { setActivePane } from "../stores/inspector-store";

describe(Inspector, () => {
  afterEach(() => {
    setMemoryMode("standard");
    setActivePane("files");
    flush();
  });

  it("shows the Files pane by default with a find input and file tree", () => {
    render(() => <Inspector />);

    const filesTab = screen.getByRole("tab", { name: "Files" });
    const contextTab = screen.getByRole("tab", { name: "Context" });

    expect(filesTab.getAttribute("aria-selected")).toBe("true");
    expect(contextTab.getAttribute("aria-selected")).toBe("false");
    expect(screen.getByLabelText("Find files")).toBeTruthy();
    expect(screen.getByText("PRODUCT.md")).toBeTruthy();
    expect(screen.queryByText("MESSAGES")).toBeNull();
  });

  it("filters the file tree from the find input", async () => {
    render(() => <Inspector />);

    const input = screen.getByLabelText("Find files") as HTMLInputElement;

    await fireEvent.input(input, { target: { value: "product" } });
    expect(screen.getByText("PRODUCT.md")).toBeTruthy();
    expect(screen.queryByText(".agents")).toBeNull();

    await fireEvent.input(input, { target: { value: "nope" } });
    expect(screen.getByText("No files match.")).toBeTruthy();
  });

  it("renders the Standard Memory context by default without mode-switch buttons", async () => {
    render(() => <Inspector />);

    await fireEvent.click(screen.getByRole("tab", { name: "Context" }));

    const context = screen.getByLabelText("Context");
    expect(within(context).getByLabelText("Standard Memory")).toBeTruthy();
    expect(
      within(context).queryByRole("button", { name: "Standard Memory" })
    ).toBeNull();
    expect(
      within(context).queryByRole("button", { name: "Observational Memory" })
    ).toBeNull();
    expect(within(context).queryByLabelText("Memory mode")).toBeNull();
  });

  it("follows the global memory mode without offering a switch inside Context", async () => {
    setMemoryMode("observational");
    flush();
    render(() => <Inspector />);

    await fireEvent.click(screen.getByRole("tab", { name: "Context" }));

    const context = screen.getByLabelText("Context");
    expect(within(context).getByLabelText("Observational Memory")).toBeTruthy();
    expect(within(context).getByText("MESSAGES")).toBeTruthy();
    expect(within(context).getByText("OBSERVATIONS")).toBeTruthy();
    expect(
      within(context).queryByRole("button", { name: "Standard Memory" })
    ).toBeNull();
    expect(
      within(context).queryByRole("button", { name: "Observational Memory" })
    ).toBeNull();
  });

  it("expands and collapses a payload entry", async () => {
    render(() => <Inspector />);

    await fireEvent.click(screen.getByRole("tab", { name: "Context" }));

    const context = screen.getByLabelText("Context");
    const payloadHead = within(context).getByRole("button", {
      name: /SYSTEM/u,
    });

    expect(payloadHead.getAttribute("aria-expanded")).toBe("false");

    await fireEvent.click(payloadHead);
    expect(payloadHead.getAttribute("aria-expanded")).toBe("true");
    expect(
      within(context).getByText(
        '{"role":"system","content":"You are Sakti Code, a desktop coding agent..."}'
      )
    ).toBeTruthy();
  });
});
