import { beforeEach, describe, expect, it } from "vitest";

import {
  colorMode,
  resolvedColorMode,
  setColorMode,
  toggleColorMode,
} from "../color-mode";

describe("color-mode", () => {
  beforeEach(() => {
    localStorage.clear();
    setColorMode("dark");
  });

  it("defaults to dark mode on documentElement", () => {
    expect(colorMode()).toBe("dark");
    expect(resolvedColorMode()).toBe("dark");
    expect(document.documentElement.classList.contains("dark")).toBeTruthy();
    expect(document.documentElement.dataset["kbTheme"]).toBe("dark");
  });

  it("persists color mode and updates documentElement when switching to light", () => {
    setColorMode("light");
    expect(colorMode()).toBe("light");
    expect(resolvedColorMode()).toBe("light");
    expect(localStorage.getItem("sakti-code-color-mode")).toBe("light");
    expect(document.documentElement.classList.contains("dark")).toBeFalsy();
    expect(document.documentElement.dataset["kbTheme"]).toBe("light");
  });

  it("toggles between dark and light", () => {
    toggleColorMode();
    expect(resolvedColorMode()).toBe("light");

    toggleColorMode();
    expect(resolvedColorMode()).toBe("dark");
  });

  it("supports system mode", () => {
    setColorMode("system");
    expect(colorMode()).toBe("system");
    expect(["dark", "light"]).toContain(resolvedColorMode());
  });
});
