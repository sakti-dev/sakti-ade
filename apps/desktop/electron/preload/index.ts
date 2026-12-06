import { contextBridge, ipcRenderer } from "electron";

interface SaktiRuntimeInfo {
  readonly httpUrl: string;
  readonly wsUrl: string;
  readonly token: string;
}

/** Mirrors `SaktiDesktopBridge` in `src/shared/lib/desktop-bridge.ts`. */
interface OpenInEditorResult {
  readonly ok: boolean;
  readonly error?: string;
}

interface SaktiDesktopBridge {
  pickFolder: () => Promise<string | null>;
  openInEditor: (filePath: string) => Promise<OpenInEditorResult>;
}

const PICK_FOLDER_CHANNEL = "sakti:pick-folder";
const OPEN_IN_EDITOR_CHANNEL = "sakti:open-in-editor";

const readArg = (prefix: string): string => {
  const entry = process.argv.find((arg) => arg.startsWith(`${prefix}=`));
  if (entry === undefined) {
    throw new Error(`missing ${prefix} in preload additionalArguments`);
  }
  return entry.slice(prefix.length + 1);
};

const saktiRuntime: SaktiRuntimeInfo = {
  httpUrl: readArg("sakti-http-url"),
  wsUrl: readArg("sakti-ws-url"),
  token: readArg("sakti-token"),
};

const saktiDesktop: SaktiDesktopBridge = {
  pickFolder: () =>
    ipcRenderer.invoke(PICK_FOLDER_CHANNEL) as Promise<string | null>,
  openInEditor: (filePath: string) =>
    ipcRenderer.invoke(
      OPEN_IN_EDITOR_CHANNEL,
      filePath
    ) as Promise<OpenInEditorResult>,
};

if (process.contextIsolated) {
  contextBridge.exposeInMainWorld("saktiRuntime", saktiRuntime);
  contextBridge.exposeInMainWorld("saktiDesktop", saktiDesktop);
} else {
  window.saktiRuntime = saktiRuntime;
  window.saktiDesktop = saktiDesktop;
}
