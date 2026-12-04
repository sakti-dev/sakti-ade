import { fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { flush } from "solid-js";
import { afterEach, describe, expect, it } from "vitest";

import { SettingsButton } from "../components/settings-button";
import { memoryMode, setMemoryMode } from "../stores/settings-store";

describe(SettingsButton, () => {
  afterEach(() => {
    setMemoryMode("standard");
    flush();
  });

  it("opens the settings panel with both memory modes", async () => {
    render(() => <SettingsButton />);

    expect(screen.queryByRole("region", { name: "Settings" })).toBeNull();

    await fireEvent.click(screen.getByRole("button", { name: "Settings" }));

    expect(screen.getByRole("region", { name: "Settings" })).toBeTruthy();
    expect(screen.getByRole("radio", { name: "Standard Memory" })).toBeTruthy();
    expect(
      screen.getByRole("radio", { name: "Observational Memory" })
    ).toBeTruthy();
  });

  it("checks the current memory mode", async () => {
    render(() => <SettingsButton />);

    await fireEvent.click(screen.getByRole("button", { name: "Settings" }));

    const standard = screen.getByRole("radio", {
      name: "Standard Memory",
    }) as HTMLInputElement;

    expect(standard.checked).toBeTruthy();
    expect(memoryMode()).toBe("standard");
  });

  it("switches the global memory mode from the panel", async () => {
    render(() => <SettingsButton />);

    await fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    const observational = screen.getByRole("radio", {
      name: "Observational Memory",
    }) as HTMLInputElement;

    await fireEvent.click(observational);
    flush();

    expect(memoryMode()).toBe("observational");
    expect(observational.checked).toBeTruthy();
  });

  it("closes the panel via Done", async () => {
    render(() => <SettingsButton />);

    await fireEvent.click(screen.getByRole("button", { name: "Settings" }));
    expect(screen.getByRole("region", { name: "Settings" })).toBeTruthy();

    await fireEvent.click(screen.getByRole("button", { name: "Done" }));
    await waitFor(() => {
      expect(screen.queryByRole("region", { name: "Settings" })).toBeNull();
    });
  });
});
