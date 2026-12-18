import { runSourceRefresh } from "./source-refresh.ts";

const args = process.argv.slice(2);
if (args.length > 1 || (args.length === 1 && args[0] !== "--force")) {
  console.error("Usage: bun run refresh:sources [--force]");
  process.exit(2);
}
try {
  const { snapshot, stale } = await runSourceRefresh(args[0] === "--force");
  if (stale) {
    console.error("Source index refresh failed. The previous snapshot is still available.");
    process.exitCode = 1;
  } else {
    console.info(`Source index ready with ${snapshot.value.length} repositories.`);
  }
} catch {
  console.error("Could not refresh the source index. Check upstream access and quota.");
  process.exitCode = 1;
}
