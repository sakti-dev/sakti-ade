import { createSignal, flush } from "solid-js";

export {
  COLOR_MODES as THEME_MODES,
  COLOR_MODE_LABELS as THEME_MODE_LABELS,
  colorMode as themeMode,
  setColorMode as setThemeMode,
} from "~/shared/lib/color-mode";
export type { ColorMode as ThemeMode } from "~/shared/lib/color-mode";

/**
 * App-level appearance/memory preferences. Agent **Profiles** (the per-role
 * harness/model/thinking presets) live in SQLite and are owned by
 * `./profiles-store.ts`.
 */

export const MEMORY_MODES = ["standard", "observational"] as const;

export type MemoryMode = (typeof MEMORY_MODES)[number];

export const MEMORY_MODE_LABELS: Record<MemoryMode, string> = {
  observational: "Observational Memory",
  standard: "Standard Memory",
};

/** `Observational Memory` is visible but disabled in Settings until post-v1. */
export const MEMORY_MODE_AVAILABLE: Record<MemoryMode, boolean> = {
  observational: false,
  standard: true,
};

const [memoryMode, setMemoryModeSignal] = createSignal<MemoryMode>("standard");

const setMemoryMode = (mode: MemoryMode): void => {
  flush(() => {
    setMemoryModeSignal(mode);
  });
};

export { memoryMode, setMemoryMode };
