import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { electronApp, is, optimizer } from "@electron-toolkit/utils";
import { startRuntimeAsync } from "@sakti-code/server";
import { BrowserWindow, app, dialog, ipcMain, shell } from "electron";

const logsDir = path.resolve(import.meta.dirname, "../../../../.logs");
const serverLogPath = path.join(logsDir, "server.log");
const uiLogPath = path.join(logsDir, "ui.log");

const appendLog = (
  filePath: string,
  level: string,
  ...args: unknown[]
): void => {
  try {
    fs.mkdirSync(logsDir, { recursive: true });
    const line = `[${new Date().toISOString()}] [${level}] ${args.map((a) => (typeof a === "string" ? a : JSON.stringify(a))).join(" ")}\n`;
    fs.appendFileSync(filePath, line);
  } catch {
    // ignore logging errors
  }
};

const origLog = console.log.bind(console);
const origErr = console.error.bind(console);
console.log = (...args: unknown[]) => {
  appendLog(serverLogPath, "info", ...args);
  origLog(...args);
};
console.error = (...args: unknown[]) => {
  appendLog(serverLogPath, "error", ...args);
  origErr(...args);
};

const runtimeArgs = (runtime: {
  httpUrl: string;
  wsUrl: string;
  token: string;
}): string[] => [
  `sakti-http-url=${runtime.httpUrl}`,
  `sakti-ws-url=${runtime.wsUrl}`,
  `sakti-token=${runtime.token}`,
];

const createWindow = (args: readonly string[]): void => {
  const mainWindow = new BrowserWindow({
    width: 1400,
    height: 900,
    minWidth: 960,
    minHeight: 600,
    show: true,
    backgroundColor: "#141416",
    autoHideMenuBar: true,
    webPreferences: {
      preload: path.join(import.meta.dirname, "../preload/index.cjs"),
      sandbox: true,
      contextIsolation: true,
      nodeIntegration: false,
      additionalArguments: [...args],
    },
  });

  mainWindow.webContents.on("console-message", (_event, level, message) => {
    appendLog(uiLogPath, `renderer:${level}`, message);
  });

  mainWindow.on("ready-to-show", () => {
    mainWindow.show();
  });

  mainWindow.webContents.setWindowOpenHandler((details) => {
    shell.openExternal(details.url);
    return { action: "deny" };
  });

  if (is.dev && process.env["ELECTRON_RENDERER_URL"]) {
    mainWindow.loadURL(process.env["ELECTRON_RENDERER_URL"]);
  } else {
    mainWindow.loadFile(
      path.join(import.meta.dirname, "../renderer/index.html")
    );
  }
};

const resolveHarnessScriptPath = (): string => {
  if (process.env.SAKTI_HARNESS) {
    return process.env.SAKTI_HARNESS;
  }
  if (process.env.SAKTI_MOCK_HARNESS === "1") {
    // Packaged: extraResources copy. Dev: resolve through the workspace package.
    if (app.isPackaged) {
      return path.join(process.resourcesPath, "harness/mock-acp-harness.mjs");
    }
    return fileURLToPath(
      import.meta.resolve("@sakti-code/server/harness/mock-acp-harness.mjs")
    );
  }
  // Prefer uv-installed mistral-vibe (~/.local/bin/vibe-acp) over older system/nix builds on PATH.
  const uvVibeAcp = path.join(os.homedir(), ".local", "bin", "vibe-acp");
  if (fs.existsSync(uvVibeAcp)) {
    return uvVibeAcp;
  }
  return "vibe-acp";
};

app.on("window-all-closed", () => {
  if (process.platform !== "darwin") {
    app.quit();
  }
});

// Do not use top-level `await app.whenReady()` here: in an ESM main process,
// top-level await suspends module evaluation before Electron's
// module-load-complete signal, so whenReady never resolves and no window
// ever opens. Same deadlock with plain CJS wrappers; async callback is safe.
const PICK_FOLDER_CHANNEL = "sakti:pick-folder";
const OPEN_IN_EDITOR_CHANNEL = "sakti:open-in-editor";

/** Native directory picker for the project dock's "+" button. */
const registerFolderPicker = (): void => {
  ipcMain.handle(PICK_FOLDER_CHANNEL, async () => {
    const result = await dialog.showOpenDialog({
      properties: ["openDirectory"],
    });
    if (result.canceled || result.filePaths.length === 0) {
      return null;
    }
    return result.filePaths[0] ?? null;
  });
};

/**
 * External editor bridge for the File tab's **Open in External Editor**
 * button. `shell.openPath` resolves to an empty string on success and to a
 * human-readable error otherwise.
 */
const registerExternalEditorOpener = (): void => {
  ipcMain.handle(OPEN_IN_EDITOR_CHANNEL, async (_event, filePath: unknown) => {
    if (typeof filePath !== "string" || !path.isAbsolute(filePath)) {
      return { error: "an absolute file path is required", ok: false };
    }
    try {
      if (!fs.statSync(filePath).isFile()) {
        return { error: "not a file", ok: false };
      }
    } catch {
      return { error: "file not found", ok: false };
    }
    const failure = await shell.openPath(filePath);
    return failure.length === 0 ? { ok: true } : { error: failure, ok: false };
  });
};

const main = async (): Promise<void> => {
  await app.whenReady();
  electronApp.setAppUserModelId("dev.sakti.code");
  registerFolderPicker();
  registerExternalEditorOpener();

  app.on("browser-window-created", (_, window) => {
    optimizer.watchWindowShortcuts(window);
  });

  try {
    const harnessScriptPath = resolveHarnessScriptPath();
    console.log("[electron-main] starting runtime", { harnessScriptPath });
    const runtime = await startRuntimeAsync({
      dbPath: path.join(app.getPath("userData"), "sakti-code.sqlite3"),
      harnessScriptPath,
    });
    console.log("[electron-main] runtime started", {
      httpUrl: runtime.httpUrl,
      wsUrl: runtime.wsUrl,
    });
    app.on("will-quit", () => {
      void runtime.stop();
    });

    const args = runtimeArgs(runtime);
    createWindow(args);
    app.on("activate", () => {
      if (BrowserWindow.getAllWindows().length === 0) {
        createWindow(args);
      }
    });
  } catch (error) {
    console.error("runtime failed to start:", error);
    app.quit();
  }
};

void main();
