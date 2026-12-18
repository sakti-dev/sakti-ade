# Managed Skills delivery plan

Build the hosted catalog first, then connect it to Sakti’s local Skills settings. Catalog browsing works without an account. Sign-in raises the live lookup limit. Installing a skill leaves it off until the user enables it for Sakti’s supported runtimes.

## Phase 1 — Build and deploy the catalog endpoint

Create a TypeScript app at `apps/skills-api` and deploy it as its own Vercel project from that directory. The working choice is Elysia v2 on Vercel’s Node runtime, pinned to an exact release. Verify route registration and Vercel OIDC on a preview deployment before wiring the desktop to it. Use the standard deployment first and consider a Node-targeted AOT build if cold-start measurements warrant it. [Elysia Vercel deployment](https://next.elysiajs.com/integrations/vercel/) · [Elysia AOT](https://next.elysiajs.com/patterns/aot/) · [skills.sh API and OIDC](https://www.skills.sh/docs/api)

### HTTP contract

| Route | Owner and behavior |
| --- | --- |
| `POST /v1/installations` | Public enrollment with its own IP-based limit. Issue one opaque anonymous installation token and return it once. Preserve the installation ID and a digest server-side for lookup and revocation. |
| `GET /v1/skills` | Accept an installation token. With no query, return the all-time leaderboard page. With a search query, return matching skills. Each row has a stable catalog ID, source, slug, display name, install count, and catalog URL. |
| `GET /v1/skill-sources` | Return a paginated index of GitHub repositories sampled from the leaderboard, with complete repository totals and GitHub stars when available. Optional search filters the index by repository name. |
| `GET /v1/skill-sources/{owner}/{repo}` | Return the full source’s skill count, aggregate installs, GitHub stars when available, and a page of its skills. The source’s totals cover all its pages. |

Require bearer authentication on catalog reads. Return `400` for invalid parameters, `401` for invalid or revoked tokens, `429` with `Retry-After` for exhausted live lookup limits, and `503` when no usable cached data exists and the backend cannot refresh it. Bound query length and page size, normalize cache keys, and construct outgoing requests from known skills.sh and GitHub endpoints. Keep Vercel OIDC, Turso credentials, and any GitHub credential in the service. Request the OIDC token in the handler that calls skills.sh. [skills.sh errors and pagination](https://www.skills.sh/docs/api) · [GitHub repository metadata](https://docs.github.com/en/rest/repos/repos#get-a-repository)

### Caching and rate limits

- Keep public catalog data in a shared Turso cache behind authentication. Start with a five-minute TTL for leaderboard pages, a shorter TTL for search, and a 30-minute TTL for source summaries. Keep the last successful snapshot for fallback. Return protected responses with private cache directives. [Turso SDK reference](https://github.com/tursodatabase/turso-docs/blob/main/sdk/ts/reference.mdx) · [Vercel cache controls](https://vercel.com/docs/caching/cache-control-headers)
- Rate-limit enrollment by IP and apply a broader ingress limit on catalog routes. Treat installation tokens as revocable anonymous credentials. A native app’s identity header or bundled secret cannot establish that a request came from Sakti. [Vercel Firewall rules](https://vercel.com/docs/vercel-firewall/vercel-waf/custom-rules) · [OAuth for native apps](https://www.rfc-editor.org/rfc/rfc8252.html#section-8.5)
- Start anonymous installs at **10 live lookups/minute**. Authenticate before reading the cache. Cached responses stay available under the broader ingress limit. On a refresh, charge the caller once for the live lookup. Use an atomic Turso update so concurrent function instances see the same budget.
- Reserve a separate shared upstream permit for **each HTTP request** to skills.sh, including source pagination and retries. Start at **480 requests in a rolling minute**, below the documented 600 per Vercel team and project. Keep credentials and rate state on the service. When an upstream `429` supplies `Retry-After`, delay further upstream traffic and serve an available snapshot. If quota storage is unavailable, withhold fresh upstream calls. [skills.sh rate limits](https://www.skills.sh/docs/api#rate-limits)
- Avoid duplicate refreshes for the same key by letting one instance refresh while others use the last snapshot or receive a retry response on a cold miss. Keep GitHub star lookups on their own cache and degrade to an absent star count if GitHub is unavailable.
- Refresh the By source index once the last successful snapshot is at least 72 hours old. Use an hourly Vercel Schedule with a private function target on Preview. The function has no public URL, and the catalog API only reads the index snapshot. Reuse the existing Turso lease and keep serving the last successful snapshot if a refresh fails. Before enabling recurrence, verify on Preview that direct HTTP requests cannot invoke the function and that an on-demand run through Vercel Schedules can refresh a due snapshot. [Vercel function targets](https://vercel.com/docs/schedules/handle-runs#function-targets)
- Record cache hits, upstream requests and `429` responses, and rejections by tier. Keep tokens and raw user search queries out of logs.

**Exit check.** On Vercel Preview, enroll a disposable installation, browse and search the catalog without an account, check one real repository with OIDC, and revoke the token. Run concurrent requests against test-sized Turso quotas to verify the cap. Cover cache reuse, stale fallback, duplicate refreshes, and `Retry-After` using upstream fixtures so the tests can exercise throttling without spending the live quota.

## Phase 2 — Connect the desktop without requiring sign-in

- Have the Rust Host enroll on first use of Discover and keep the token in the OS credential store. The NSH Client calls local Host routes. Record enrollment backoff so opening Settings repeatedly after a transient failure does not repeatedly mint tokens. Keep the rest of Sakti usable during service outages.
- In **Installed skills**, group by `source` from `~/.agents/.skill-lock.json` after confirming the corresponding skill exists. Deduplicate aliases to the same installation. Show sources without lockfile metadata under **Local installs**. Store enablement in Sakti’s local database, with newly discovered skills off.
- In **Discover on skills.sh**, default to **All skills** and show per-skill installs. **By source** browses the separate source index, with skill counts, total installs, and stars on collapsed rows. Expand a source to get its skill list. Keep search, browse, and installed skills usable independently.
- Use the pinned `skill` Rust crate for the explicit Install action. Resolve one exact catalog skill in its GitHub repository. Give the crate a Sakti-only registry and a private staging directory with project-scope copy mode. Validate the selected skill tree before copying, since the crate follows symlinks. Publish the files under the Host's skills directory (`~/.sakti/host/skills` in production), keyed by source and slug in SQLite, with enablement off. A failed install leaves existing files and enablement intact. Keep discovering externally installed skills through `~/.agents/.skill-lock.json`. [Crate installer](https://docs.rs/skill/0.8.3/skill/manager/struct.SkillManager.html#method.install_skill) · [Crate copy behavior](https://docs.rs/crate/skill/0.8.3/source/src/installer/fs.rs)
- The Linux proof of concept built `skill` 0.8.3 with Forge using the `network` feature and telemetry disabled. With network access blocked and the filesystem read-only outside the fixture, it copied one of two skills and its nested supporting file into the Sakti-owned directory. Keep this isolation check when wiring the production installer, and cover remote fetch, failed installs, and SQLite enablement at that point.

**Exit check.** A fresh desktop install can open Discover, browse, search, and install without logging in. Hitting the live limit shows when search can retry. A service outage leaves locally installed skills, toggles, and other Sakti workflows available.

## Phase 3 — Give signed-in accounts a higher limit

Add an optional native-app login through the system browser using authorization code with PKCE. Verify the account token server-side and start at **30 live lookups/minute per account**, shared across devices. For a single request, use either the verified account tier or the anonymous tier. Keep installation and account credentials independently revocable. Reserve some shared upstream capacity for signed-in requests so anonymous spikes cannot consume it all. Logout returns the desktop to its anonymous tier. [OAuth for native apps](https://www.rfc-editor.org/rfc/rfc8252.html)

**Exit check.** Two signed-in devices share the same account budget. An anonymous token continues to work at its lower limit. Losing or revoking a login does not prevent anonymous browsing or affect locally enabled skills.

## Phase 4 — Deliver enabled skills through the runtimes

Give supported runtimes a short catalog of enabled skills and a Host-owned `read_skill` tool. Check enablement on every call and restrict supporting file reads to the selected skill directory. A disabled skill immediately stops resolving through that tool. Refresh the advertised catalog at the next turn or session boundary supported by the adapter. Previously loaded text may remain in conversation history.

The Host now exposes `read_skill` through eligible lifecycle grants. The deterministic ACP Plan test reads a skill and confirms it disappears on the next turn after disable and Host restart. The grant tests cover immediate revocation, imported skills and restricted supporting-file reads. Verify's independent evidence grant is outside this initial delivery. Stock runtime discovery and cold-resume conformance are still open.

Prove fresh-start and cold-resume suppression with separate home and repository sentinel skills. Start with Pi and Vibe, where existing launch controls can be exercised. Then verify Codex and Antigravity against the actual launch paths before marking them supported in Providers. One global toggle feeds every supported runtime. Project Onboarding can suggest skills from the installed catalog and leave enablement to the user.

**Exit check.** A fresh installation exposes zero managed skills. Enabling one skill makes it callable through Sakti on every supported runtime. Disabling it survives cold resume, and neither native sentinel reappears.
