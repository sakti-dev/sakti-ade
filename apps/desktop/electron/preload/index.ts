import { electronAPI } from "@electron-toolkit/preload";
import { contextBridge } from "electron";

interface SaktiRuntimeInfo {
  readonly httpUrl: string;
  readonly wsUrl: string;
  readonly token: string;
}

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

if (process.contextIsolated) {
  contextBridge.exposeInMainWorld("electron", electronAPI);
  contextBridge.exposeInMainWorld("saktiRuntime", saktiRuntime);
} else {
  // @ts-expect-error no window typing here
  window.electron = electronAPI;
  // @ts-expect-error no window typing here
  window.saktiRuntime = saktiRuntime;
}
