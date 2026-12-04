import { createSignal, flush } from "solid-js";

export const COLOR_MODES = ["dark", "light", "system"] as const;

export type ColorMode = (typeof COLOR_MODES)[number];
export type ResolvedColorMode = "dark" | "light";

export const COLOR_MODE_LABELS: Record<ColorMode, string> = {
  dark: "Dark",
  light: "Light",
  system: "System",
};

const STORAGE_KEY = "sakti-code-color-mode";
const DARK_MEDIA_QUERY = "(prefers-color-scheme: dark)";

const readStoredMode = (): ColorMode => {
  if (typeof localStorage === "undefined") {
    return "dark";
  }
  const stored = localStorage.getItem(STORAGE_KEY);
  if (stored === "dark" || stored === "light" || stored === "system") {
    return stored;
  }
  return "dark";
};

const getSystemMode = (): ResolvedColorMode => {
  if (
    typeof window === "undefined" ||
    typeof window.matchMedia !== "function"
  ) {
    return "dark";
  }
  return window.matchMedia(DARK_MEDIA_QUERY).matches ? "dark" : "light";
};

const resolveMode = (mode: ColorMode): ResolvedColorMode =>
  mode === "system" ? getSystemMode() : mode;

const applyToDocument = (resolved: ResolvedColorMode): void => {
  if (typeof document === "undefined") {
    return;
  }
  const root = document.documentElement;
  root.classList.toggle("dark", resolved === "dark");
  root.dataset["kbTheme"] = resolved;
};

const initialMode = readStoredMode();
const [colorMode, setColorModeSignal] = createSignal<ColorMode>(initialMode);
const [resolvedColorMode, setResolvedColorModeSignal] =
  createSignal<ResolvedColorMode>(resolveMode(initialMode));

applyToDocument(resolvedColorMode());

if (typeof window !== "undefined" && typeof window.matchMedia === "function") {
  const media = window.matchMedia(DARK_MEDIA_QUERY);
  const handleChange = () => {
    if (colorMode() !== "system") {
      return;
    }
    const next = getSystemMode();
    setResolvedColorModeSignal(next);
    applyToDocument(next);
    flush();
  };
  media.addEventListener("change", handleChange);
}

export const setColorMode = (mode: ColorMode): void => {
  setColorModeSignal(mode);
  const resolved = resolveMode(mode);
  setResolvedColorModeSignal(resolved);
  if (typeof localStorage !== "undefined") {
    localStorage.setItem(STORAGE_KEY, mode);
  }
  applyToDocument(resolved);
  flush();
};

export const toggleColorMode = (): void => {
  setColorMode(resolvedColorMode() === "dark" ? "light" : "dark");
};

export { colorMode, resolvedColorMode };
