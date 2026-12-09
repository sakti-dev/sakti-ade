export const SELECTION_MULTI_CLICK_INTERVAL_MS = 450;

export const isMacPlatform = (
  platform: string = typeof navigator !== "undefined" ? navigator.platform : ""
): boolean => /mac|iphone|ipad|ipod/iu.test(platform);

export const US_SHIFTED_TO_UNSHIFTED_KEYS = new Map<string, string>([
  ["!", "1"],
  ["@", "2"],
  ["#", "3"],
  ["$", "4"],
  ["%", "5"],
  ["^", "6"],
  ["&", "7"],
  ["*", "8"],
  ["(", "9"],
  [")", "0"],
  ["_", "-"],
  ["+", "="],
  ["{", "["],
  ["}", "]"],
  ["|", "\\"],
  [":", ";"],
  ['"', "'"],
  ["<", ","],
  [">", "."],
  ["?", "/"],
  ["~", "`"],
]);

export const resolveEventKeys = (
  event: Pick<
    KeyboardEvent,
    "key" | "code" | "altKey" | "ctrlKey" | "metaKey" | "shiftKey"
  >
): Set<string> => {
  const keys = new Set<string>();
  if (event.key) {
    keys.add(event.key.toLowerCase());
  }
  if (event.code.startsWith("Key") && event.code.length === 4) {
    keys.add(event.code.slice(3).toLowerCase());
  }
  return keys;
};

export const observeResize = (
  target: HTMLElement,
  onResize: () => void
): (() => void) => {
  if (typeof ResizeObserver === "undefined") {
    return () => {};
  }
  let rafId: number | null = null;
  const observer = new ResizeObserver(() => {
    if (rafId !== null) {
      cancelAnimationFrame(rafId);
    }
    rafId = requestAnimationFrame(() => {
      rafId = null;
      onResize();
    });
  });
  observer.observe(target);
  return () => {
    if (rafId !== null) {
      cancelAnimationFrame(rafId);
    }
    observer.disconnect();
  };
};

export const isMonospaceFamily = (family: string): boolean => {
  const trimmed = family.trim();
  return trimmed.length > 0;
};
