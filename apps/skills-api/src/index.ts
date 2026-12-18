import { getVercelOidcToken } from "@vercel/oidc";
import { createApp } from "./app.ts";
import { defaults, type Log } from "./catalog.ts";
import { connect, required } from "./config.ts";
import { Store } from "./store.ts";

const log: Log = (event, fields) => console.info(JSON.stringify({ event, ...fields }));

// Register routes during the AOT build and open the database on the first request.
export const app = createApp(() => {
  const addressKey = required("SKILLS_IP_HASH_KEY");
  if (addressKey.length < 32) throw new Error("SKILLS_IP_HASH_KEY must be at least 32 characters");
  return {
    store: new Store(connect()),
    now: Date.now,
    fetch,
    upstreamToken: getVercelOidcToken,
    githubToken: process.env.SKILLS_GITHUB_TOKEN,
    limits: defaults,
    log,
    addressKey,
    // Vercel overwrites this header. Local development shares a single IP bucket.
    clientAddress: (request) => process.env.VERCEL === "1"
      ? request.headers.get("x-vercel-forwarded-for") : "127.0.0.1",
  };
}, log);
