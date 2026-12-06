import { defineConfig } from "vite-plus";

export default defineConfig({
  run: {
    tasks: {
      build: {
        command: "electron-vite build",
        dependsOn: [{ task: "build", from: "dependencies" }],
        cache: {
          input: [{ auto: true }, "!out/**"],
          output: ["out/**"],
        },
      },
      dev: {
        command: "node scripts/dev.mjs",
        cache: false,
        dependsOn: [{ task: "build", from: "dependencies" }],
      },
      typecheck: {
        command: "tsc --noEmit",
        dependsOn: [{ task: "build", from: "dependencies" }],
      },
      test: {
        command: "vitest run",
        dependsOn: [{ task: "build", from: "dependencies" }],
      },
    },
  },
});
