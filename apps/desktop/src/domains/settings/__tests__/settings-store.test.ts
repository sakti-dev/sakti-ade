import { flush } from "solid-js";
import { beforeEach, describe, expect, it } from "vitest";

import {
  coerceMemoryMode,
  MEMORY_MODE_LABELS,
  memoryMode,
  setMemoryMode,
  setThemeMode,
  themeMode,
} from "../stores/settings-store";

describe("settings store", () => {
  beforeEach(() => {
    setMemoryMode("standard");
    setThemeMode("dark");
    flush();
  });

  it("defaults to Standard Memory", () => {
    expect(memoryMode()).toBe("standard");
    expect(MEMORY_MODE_LABELS.standard).toBe("Standard Memory");
    expect(MEMORY_MODE_LABELS.observational).toBe("Observational Memory");
  });

  it("locks the runtime to Standard Memory when observational is requested", () => {
    // v1 disables Observational Memory: a stale stored value (or a future
    // toggle) coerces back instead of switching the Inspector off Standard.
    setMemoryMode("observational");
    flush();
    expect(memoryMode()).toBe("standard");
    expect(coerceMemoryMode("observational")).toBe("standard");
    expect(coerceMemoryMode("standard")).toBe("standard");

    setMemoryMode("standard");
    flush();
    expect(memoryMode()).toBe("standard");
  });

  it("toggles between dark and light theme and updates html class", () => {
    expect(themeMode()).toBe("dark");
    expect(document.documentElement.classList.contains("dark")).toBeTruthy();

    setThemeMode("light");
    expect(themeMode()).toBe("light");
    expect(document.documentElement.classList.contains("dark")).toBeFalsy();

    setThemeMode("dark");
    expect(document.documentElement.classList.contains("dark")).toBeTruthy();
  });
});
