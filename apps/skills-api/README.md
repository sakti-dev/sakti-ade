# Sakti Skills API

The desktop Host uses this Elysia service to browse the skills.sh catalog without an account. The Vercel project authenticates to skills.sh through OIDC. Installation tokens authenticate clients to this service. See the [delivery plan](../../docs/plans/managed-skills.md).

## Development

From this directory, run the following checks. Tests use Node, disposable libSQL databases, and upstream fixtures.

```sh
bun install --frozen-lockfile
bun run check
bun run test
bun run build
```

Use `bun run dev` with the Vercel CLI for an environment that can obtain OIDC. Link the directory to the Vercel project. Enable OIDC Federation in the project settings and make the following variables available to the function and the terminal running the migration. Keep Preview on a separate Turso database from Production.

| Variable | Purpose |
| --- | --- |
| `TURSO_DATABASE_URL` | Remote Turso libSQL URL |
| `TURSO_AUTH_TOKEN` | Database access, including writes for cache and rate limits |
| `SKILLS_IP_HASH_KEY` | Random server-only key of at least 32 characters for enrollment IP bucketing |
| `SKILLS_GITHUB_TOKEN` | Optional token for GitHub repository metadata |

Run `bun run migrate` once for the target database before serving traffic. The command can be rerun. Deploy on Vercel with this directory as the project root. Vercel runs the Bun-targeted Elysia AOT build, which requires every route to compile ahead of time. The Bun Function at `api/catalog.js` serves the resulting `dist/index.js`, and `vercel.json` routes `/v1/` requests to it. Run the build again after changing source while developing locally. [Elysia AOT](https://next.elysiajs.com/patterns/aot/) · [Vercel Bun runtime](https://vercel.com/docs/functions/runtimes/bun)

Configure Vercel Firewall to rate-limit the catalog and enrollment paths by IP. The API itself enforces enrollment per IP and ingress per installation. [Vercel Firewall rules](https://vercel.com/docs/vercel-firewall/vercel-waf/custom-rules)

## Catalog requests

| Method and path | Behavior |
| --- | --- |
| `POST /v1/installations` | Returns `installationId` and `token`. Save the token at enrollment because the server stores its digest. |
| `GET /v1/skills?page=0&limit=25` | Returns an all-time leaderboard page with per-skill install counts. |
| `GET /v1/skills?q=rust&limit=25` | Returns the first set of matches. Search accepts two or more characters and uses a single result page. |
| `GET /v1/skill-sources?page=0&limit=25` | Lists indexed GitHub sources by total installs. Optional `q` filters repository names and supports pagination. Each row includes skill count, total installs, and GitHub stars when available. |
| `GET /v1/skill-sources/mattpocock/skills?page=0&limit=25` | Returns a page of the source’s skills, totals for the whole source, and GitHub stars if available. |

Send `Authorization: Bearer <token>` on catalog reads. Responses have private cache headers. A catalog response with `stale: true` comes from a previously successful refresh. It can include `retryAfterSeconds`. Rate-limited requests with no cached result return `429` and `Retry-After`. The cache retains successful snapshots for up to seven days before cleanup, and GitHub stars can be null.

### Source index refresh

A private Vercel Schedule checks the index hourly and rebuilds it once the last successful snapshot is 72 hours old. The function has no public URL. Each rebuild scans up to four leaderboard pages of 250 skills and calculates complete totals for up to 40 GitHub repositories. The catalog route reads the saved snapshot. It returns `503` until the first refresh succeeds, then keeps serving the last good snapshot through refresh failures. [Vercel function targets](https://vercel.com/docs/schedules/handle-runs#function-targets)

With the target Turso credentials and a Vercel OIDC token available, operators can run `bun run refresh:sources` manually. Pass `--force` to rebuild a fresh snapshot. On Preview, the schedule starts inactive and can be invoked from Vercel before enabling recurrence. [Managing Vercel schedules](https://vercel.com/docs/schedules/manage)

An operator can revoke an installation by running this statement on the service database with the installation ID. The next request using its token is rejected.

```sql
UPDATE installations
SET revoked_at = unixepoch() * 1000
WHERE id = ? AND revoked_at IS NULL;
```
