import { getVercelOidcToken } from "@vercel/oidc";
import { createCatalog, defaults } from "./catalog.ts";
import { connect } from "./config.ts";
import { Store } from "./store.ts";

export async function runSourceRefresh(force = false) {
  const db = connect();
  try {
    const catalog = createCatalog({
      store: new Store(db),
      now: Date.now,
      fetch,
      upstreamToken: getVercelOidcToken,
      githubToken: process.env.SKILLS_GITHUB_TOKEN,
      limits: defaults,
      log: (event, fields) => console.info(JSON.stringify({ event, ...fields })),
    });
    return await catalog.refreshSources(force);
  } finally {
    db.close();
  }
}
