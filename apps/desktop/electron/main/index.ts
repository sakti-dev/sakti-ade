import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

import { electronApp, is, optimizer } from "@electron-toolkit/utils";
import { startRuntimeAsync } from "@sakti-code/server";
import { BrowserWindow, app, dialog, ipcMain, shell } from "electron";

/**
 * One JSON object per line, so every log file stays jq-queryable. A failed
 * append is swallowed: logging must never take the app down.
 */
const appendNdjson = (filePath: string, record: object): void => {
  try {
    fs.mkdirSync(path.dirname(filePath), { recursive: true });
    fs.appendFileSync(filePath, `${JSON.stringify(record)}\n`);
  } catch {
    // ignore logging errors
  }
};

/**
 * Captures main-process console output that predates pino (the logger's
 * console fallback, Electron main's own lines, library noise) into the same
 * boot's server NDJSON file with a `console` scope, so the file stays pure
 * JSON even for non-migrated output.
 */
const installConsoleCapture = (serverLogPath: string): void => {
  const capture =
    (level: "info" | "error", original: (...args: unknown[]) => void) =>
    (...args: unknown[]): void => {
      appendNdjson(serverLogPath, {
        time: new Date().toISOString(),
        level,
        scope: "console",
        event: "raw",
        args,
      });
      original(...args);
    };
  console.log = capture("info", console.log.bind(console));
  console.error = capture("error", console.error.bind(console));
};

/** Electron `console-message` levels: 0 verbose, 1 info, 2 warning, 3 error. */
const isRendererWarning = (level: number): boolean => level >= 2;

const runtimeArgs = (runtime: {
  httpUrl: string;
  wsUrl: string;
  token: string;
}): string[] => [
  `sakti-http-url=${runtime.httpUrl}`,
  `sakti-ws-url=${runtime.wsUrl}`,
  `sakti-token=${runtime.token}`,
];

const createWindow = (args: readonly string[], uiLogPath: string): void => {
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
    // Renderer chatter (every render log, extension noise) is voluminous;
    // only warnings and errors reach this boot's UI log.
    if (!isRendererWarning(level)) {
      return;
    }
    appendNdjson(uiLogPath, {
      time: new Date().toISOString(),
      level: level >= 3 ? "error" : "warn",
      scope: "renderer",
      event: "renderer.console",
      message,
    });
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
    // Dev logs stay in the repo's `.logs` (where the legacy flat logs live,
    // so their removal on first boot lands there); packaged builds write
    // under userData, which is always writable.
    const logsDir = app.isPackaged
      ? path.join(app.getPath("userData"), ".logs")
      : path.resolve(import.meta.dirname, "../../../../.logs");
    console.log("[electron-main] starting runtime", { harnessScriptPath });
    const runtime = await startRuntimeAsync({
      dbPath: path.join(app.getPath("userData"), "sakti-code.sqlite3"),
      harnessScriptPath,
      logsDir,
    });
    installConsoleCapture(runtime.serverLogPath);
    console.log("[electron-main] runtime started", {
      httpUrl: runtime.httpUrl,
      wsUrl: runtime.wsUrl,
      logsDir,
    });
    app.on("will-quit", () => {
      void runtime.stop();
    });

    const args = runtimeArgs(runtime);
    createWindow(args, runtime.uiLogPath);
    app.on("activate", () => {
      if (BrowserWindow.getAllWindows().length === 0) {
        createWindow(args, runtime.uiLogPath);
      }
    });
  } catch (error) {
    console.error("runtime failed to start:", error);
    app.quit();
  }
};

void main();
