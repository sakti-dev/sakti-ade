import { fireEvent, render, screen } from "@solidjs/testing-library";
import { describe, expect, it } from "vitest";

import { App } from "../app";

describe(App, () => {
  it("renders the 3-pane layout with sidebar, main content, and inspector", () => {
    render(() => <App />);

    expect(screen.getByRole("heading", { name: "Sakti Code" })).toBeTruthy();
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
    expect(screen.getAllByText("api-gateway").length).toBeGreaterThan(0);
  });
});
