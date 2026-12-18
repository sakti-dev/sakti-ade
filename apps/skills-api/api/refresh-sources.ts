import { handleSchedule } from "@vercel/schedules";
import { runSourceRefresh } from "../src/source-refresh.ts";

const refresh = handleSchedule(async ({ executionId }) => {
  try {
    const { snapshot, stale } = await runSourceRefresh();
    if (stale) throw new Error("No fresh source index available");
    console.info(JSON.stringify({
      event: "source_index_ready",
      executionId,
      repositories: snapshot.value.length,
      storedAt: snapshot.storedAt,
    }));
  } catch {
    console.error(JSON.stringify({ event: "source_index_refresh_failed", executionId }));
    throw new Error("Source index refresh failed");
  }
});

Bun.serve({ fetch: refresh });
