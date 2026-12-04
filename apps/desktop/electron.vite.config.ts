import path from "node:path";

import solid from "@solidjs/vite-plugin";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "electron-vite";

export default defineConfig({
  main: {
    build: {
      rollupOptions: {
        input: path.resolve(import.meta.dirname, "electron/main/index.ts"),
        external: ["electron", /^@sakti-code\//u],
      },
    },
  },
  preload: {
    build: {
      // Sandboxed preloads cannot use ESM import; emit CJS and bundle everything except electron
      externalizeDeps: false,
      rollupOptions: {
        input: path.resolve(import.meta.dirname, "electron/preload/index.ts"),
        external: ["electron"],
        output: { format: "cjs", entryFileNames: "[name].cjs" },
      },
    },
  },
  renderer: {
    root: path.resolve(import.meta.dirname, "src"),
    resolve: {
      alias: {
        "~": path.resolve(import.meta.dirname, "src"),
        "solid-js/web": "@solidjs/web",
      },
    },
    plugins: [solid(), tailwindcss()],
    optimizeDeps: { exclude: ["@ui-sdk/core"] },
    build: {
      rollupOptions: {
        input: path.resolve(import.meta.dirname, "src/index.html"),
      },
    },
  },
});
