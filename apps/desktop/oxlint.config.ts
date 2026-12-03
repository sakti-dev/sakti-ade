import { defineConfig } from "oxlint";
import solid from "ultracite/oxlint/solid";
import vitest from "ultracite/oxlint/vitest";

import root from "../../oxlint.config.mts";

// Oxlint lints each file with its nearest config alone, so this extends the
// root config and repeats the properties that extends doesn't carry over.
export default defineConfig({
  env: root.env,
  extends: [root, solid, vitest],
  ignorePatterns: root.ignorePatterns,
});
