/**
 * Types for the preload bridge (`apps/desktop/preload`) and typed helpers to
 * reach it. The renderer never imports electron directly; everything goes
 * through the `saktiDesktop` context-bridge API.
 */

export interface OpenInEditorResult {
  readonly ok: boolean;
  /** Reason the host editor could not open the file; absent on success. */
  readonly error?: string;
}

export interface SaktiDesktopBridge {
  /** Opens the native folder picker; null when the user cancels. */
  pickFolder: () => Promise<string | null>;
  /** Opens an absolute path in the host editor; never throws. */
  openInEditor: (filePath: string) => Promise<OpenInEditorResult>;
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

const getBridge = (): SaktiDesktopBridge | undefined =>
  typeof window === "undefined" ? undefined : window.saktiDesktop;

/** Picks a folder via the native dialog; null when unavailable or cancelled. */
export const pickFolder = (): Promise<string | null> => {
  const bridge = getBridge();
  if (!bridge) {
    return Promise.resolve(null);
  }
  return bridge.pickFolder();
};

/**
 * Opens `filePath` (absolute) in the host editor through the Electron main
 * process. Browser/test environments without the bridge report a clean
 * failure instead of throwing.
 */
export const openInEditor = async (
  filePath: string
): Promise<OpenInEditorResult> => {
  const bridge = getBridge();
  if (!bridge) {
    return { error: "external editor unavailable", ok: false };
  }
  try {
    return await bridge.openInEditor(filePath);
  } catch (error) {
    return {
      error: error instanceof Error ? error.message : "unknown error",
      ok: false,
    };
  }
};
