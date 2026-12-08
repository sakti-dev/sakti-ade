import { defineConfig } from "vite-plus";

export default defineConfig({
  lint: {
    options: {
      typeAware: true,
      typeCheck: true,
    },
  },
  pack: {
    // The mock harness is bundled as a standalone entry so it can be spawned
    // as a plain Node subprocess from the packaged app.
    entry: [
      "src/index.ts",
      "src/mission/orchestration-snapshot.ts",
      "src/harness/mock-acp-harness.ts",
      "src/mcp/acp-mcp-stdio-bridge.ts",
    ],
    dts: {},
    exports: false,
    clean: true,
  },
  test: {
    environment: "node",
    include: ["src/**/__tests__/**/*.test.ts"],
    testTimeout: 20_000,
  },
});
