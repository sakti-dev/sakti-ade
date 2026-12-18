import { aot } from "elysia/plugin/aot/bun";

const entry = "src/index.ts";
await Bun.build({
  entrypoints: [entry],
  outdir: "dist",
  target: "bun",
  plugins: [aot(entry, { target: "bun", strip: true })],
});
