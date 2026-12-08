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
    // The suite must never reach GitHub or seed `~/.sakti`: the runtime boot
    // and every session start would otherwise install a `codedb` binary. The
    // provisioner's own tests inject explicit options instead of this env.
    env: { SAKTI_CODEDB_AUTO_INSTALL: "0" },
    testTimeout: 20_000,
  },
});
