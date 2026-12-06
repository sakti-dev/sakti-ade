/**
 * Types for the preload bridge (`apps/desktop/preload`) and typed helpers to
 * reach it. The renderer never imports electron directly; everything goes
 * through the `saktiDesktop` context-bridge API.
 */

export interface SaktiDesktopBridge {
  /** Opens the native folder picker; null when the user cancels. */
  pickFolder: () => Promise<string | null>;
}

export interface SaktiRuntimeInfo {
  readonly httpUrl: string;
  readonly wsUrl: string;
  readonly token: string;
}

declare global {
  interface Window {
    saktiDesktop?: SaktiDesktopBridge;
    saktiRuntime?: SaktiRuntimeInfo;
  }
}

/** Picks a folder via the native dialog; null when unavailable or cancelled. */
export const pickFolder = (): Promise<string | null> => {
  const bridge =
    typeof window === "undefined" ? undefined : window.saktiDesktop;
  if (!bridge) {
    return Promise.resolve(null);
  }
  return bridge.pickFolder();
};
