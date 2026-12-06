import { createRouter, defineRoutes, hashHistory } from "@solidjs/router";
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";

import { SettingsButton } from "../components/settings-button";

/**
 * The gear is a router link now, so the test mounts it inside a router with a
 * `/settings` stub: clicking it must navigate instead of opening a popover.
 */
const SettingsRoute = () => {
  const Router = createRouter({
    history: hashHistory(),
    routes: defineRoutes([
      { component: () => <SettingsButton />, path: "/" },
      { component: () => <p>Settings page</p>, path: "/settings" },
    ]),
  });
  return <Router />;
};

describe(SettingsButton, () => {
  afterEach(() => {
    window.location.hash = "";
    flush();
  });

  it("navigates to the dedicated settings route instead of opening a popover", async () => {
    window.location.hash = "";
    render(() => <SettingsRoute />);

    expect(screen.queryByText("Settings page")).toBeNull();
    expect(screen.queryByRole("region", { name: "Settings" })).toBeNull();

    await fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    flush();

    expect(screen.getByText("Settings page")).toBeTruthy();
    expect(window.location.hash).toBe("#/settings");
    expect(screen.queryByRole("region", { name: "Settings" })).toBeNull();
  });
});
