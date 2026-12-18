import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import { pathToFileURL } from "node:url";
import { createClient } from "@libsql/client";
import { createApp } from "../src/app.ts";
import { createCatalog, defaults, type Limits } from "../src/catalog.ts";
import { sourceIndexKey, Store } from "../src/store.ts";

const minute = 60_000;
const source = "mattpocock/skills";
const sample = (slug: string, installs: number) => ({
  id: source + "/" + slug, source, slug, name: slug, installs,
  url: "https://skills.sh/" + source + "/" + slug,
});
const first = sample("tdd", 30);
const second = sample("grilling", 15);

type Reply = { status: number; headers: Headers; body: Record<string, unknown> };
type Peer = (url: URL) => Response | Promise<Response>;

async function fixture(t: TestContext, overrides: Partial<Limits> = {}, mock?: Peer) {
  const folder = await mkdtemp(join(tmpdir(), "sakti-skills-test-"));
  const url = pathToFileURL(join(folder, "catalog.db")).href;
  const db = createClient({ url });
  const replica = createClient({ url });
  t.after(async () => {
    db.close();
    replica.close();
    await rm(folder, { recursive: true, force: true });
  });
  const store = new Store(db);
  await store.migrate();
  let time = 1_800_000_000_000;
  let tokenReads = 0;
  const calls: URL[] = [];

  function defaultReply(url: URL): Response {
    const page = Number(url.searchParams.get("page") ?? 0);
    if (url.hostname === "api.github.com") return Response.json({ stargazers_count: 100 });
    if (url.pathname.endsWith("/search")) return Response.json({ data: [first] });
    if (url.searchParams.has("source")) {
      return Response.json({
        data: [page === 0 ? first : second], pagination: { page, hasMore: page === 0, total: 2 },
      });
    }
    return Response.json({ data: [first], pagination: { page, hasMore: true, total: 400 } });
  }

  function options(instance: Store) {
    return {
      store: instance,
      now: () => time,
      fetch: async (input: URL, init: RequestInit) => {
        const url = new URL(String(input));
        calls.push(url);
        assert.equal(new Headers(init?.headers).get("authorization"),
          url.hostname === "skills.sh" ? "Bearer test-oidc" : null);
        return mock ? mock(url) : defaultReply(url);
      },
      upstreamToken: async () => {
        tokenReads++;
        return "test-oidc";
      },
      addressKey: "test fixture key",
      clientAddress: (request: Request) => request.headers.get("test-address") ?? "127.0.0.1",
      limits: { ...defaults, ...overrides },
      log: () => {},
    };
  }
  const app = createApp(options(store));
  const otherApp = createApp(options(new Store(replica)));

  async function request(path: string, bearer?: string, options?: { other?: boolean; address?: string }): Promise<Reply> {
    const headers = new Headers();
    if (bearer) headers.set("authorization", "Bearer " + bearer);
    if (options?.address) headers.set("test-address", options.address);
    const response = await (options?.other ? otherApp : app).handle(new Request("http://localhost" + path, {
      method: path === "/v1/installations" ? "POST" : "GET", headers,
    }));
    return { status: response.status, headers: response.headers, body: await response.json() };
  }

  async function enroll(address?: string) {
    const { status, body } = await request("/v1/installations", undefined, { address });
    assert.equal(status, 201, JSON.stringify(body));
    assert.equal(typeof body.token, "string");
    assert.equal(typeof body.installationId, "string");
    return { token: String(body.token), id: String(body.installationId) };
  }

  return {
    request, enroll, calls, db, store, replica: new Store(replica),
    refreshSources: createCatalog(options(store)).refreshSources,
    advance: (ms: number) => { time += ms; },
    now: () => time,
    tokenReads: () => tokenReads,
  };
}

test("source index serves complete repository totals without contacting upstream during browsing", async (t) => {
  const otherSource = "other/skills";
  const otherSkill = { ...sample("other", 12), source: otherSource, id: otherSource + "/other" };
  let broken = false;
  const f = await fixture(t, {}, (url) => {
    if (broken) return new Response(null, { status: 503 });
    if (url.hostname === "api.github.com") {
      return url.pathname.endsWith(otherSource)
        ? new Response(null, { status: 404 })
        : Response.json({ stargazers_count: 100 });
    }
    const repo = url.searchParams.get("source");
    const page = Number(url.searchParams.get("page"));
    if (repo === source) {
      return Response.json({
        data: [page === 0 ? first : second], pagination: { page, hasMore: page === 0, total: 2 },
      });
    }
    if (repo === otherSource) {
      return Response.json({ data: [otherSkill], pagination: { page, hasMore: false, total: 1 } });
    }
    assert.equal(url.searchParams.get("per_page"), "250");
    return Response.json({
      data: page === 0 ? [first] : [first, otherSkill],
      pagination: { page, hasMore: page === 0, total: 2 },
    });
  });
  const { token } = await f.enroll();
  const route = "/v1/skill-sources";
  assert.equal((await f.request(route)).status, 401);
  assert.equal((await f.request(route, token)).status, 503);
  assert.equal(f.calls.length, 0);
  const refreshed = await f.refreshSources();
  assert.equal(refreshed.stale, false);
  const calls = f.calls.length;
  const day = 24 * 60 * minute;
  // A snapshot written before the cadence change still uses the new age limit.
  await f.db.execute({
    sql: "UPDATE catalog_cache SET fresh_until = ? WHERE key = ?",
    args: [f.now() + day, sourceIndexKey],
  });
  f.advance(3 * day - 1);
  assert.equal((await f.refreshSources()).stale, false);
  const firstPage = await f.request(route + "?limit=1", token, { other: true });
  assert.deepEqual(firstPage.body.sources, [{ source, skillCount: 2, totalInstalls: 45, stars: 100 }]);
  assert.equal(firstPage.body.hasMore, true);
  assert.equal(firstPage.body.total, 2);
  const secondPage = await f.request(route + "?q=skills&page=1&limit=1", token);
  assert.deepEqual(secondPage.body.sources, [{ source: otherSource, skillCount: 1, totalInstalls: 12, stars: null }]);
  assert.equal(secondPage.body.hasMore, false);
  assert.deepEqual((await f.request(route + "?q=unmatched", token)).body.sources, []);
  assert.equal(f.calls.length, calls);

  broken = true;
  f.advance(1);
  assert.equal((await f.refreshSources()).stale, true);
  assert.ok(f.calls.length > calls);
  const stale = await f.request(route, token);
  assert.equal(stale.body.stale, true);
  assert.equal(stale.body.total, 2);

  broken = false;
  const recovered = await f.refreshSources();
  assert.equal(recovered.stale, false);
  assert.equal(recovered.snapshot.storedAt, f.now());
  assert.equal((await f.request(route, token)).body.stale, false);
});

test("anonymous enrollment, private cache reuse, and revocation across instances", async (t) => {
  const f = await fixture(t);
  assert.equal((await f.request("/v1/skills")).status, 401);
  const { token, id } = await f.enroll();
  const { rows } = await f.db.execute("SELECT token_digest FROM installations");
  assert.notEqual(rows[0].token_digest, token);
  assert.match(String(rows[0].token_digest), /^[a-f\d]{64}$/);
  const browse = await f.request("/v1/skills", token);
  assert.equal(browse.status, 200);
  assert.deepEqual(browse.body, { skills: [first], page: 0, total: 400, hasMore: true, stale: false });
  assert.equal(browse.headers.get("cache-control"), "private, no-store");
  assert.equal((await f.request("/v1/skills?page=0&limit=25", token, { other: true })).status, 200);
  assert.equal(f.calls.length, 1);
  assert.equal(f.tokenReads(), 1);

  await f.db.execute({ sql: "UPDATE installations SET revoked_at = ? WHERE id = ?", args: [f.now(), id] });
  assert.equal((await f.request("/v1/skills", token, { other: true })).status, 401);
});

test("rejects invalid pagination and bounds anonymous enrollment", async (t) => {
  const f = await fixture(t, { enrollment: { maximum: 1, milliseconds: minute } });
  const { token } = await f.enroll();
  const repeated = await f.request("/v1/installations");
  assert.equal(repeated.status, 429);
  assert.equal(repeated.headers.get("retry-after"), "60");
  await f.enroll("192.0.2.2");
  for (const path of ["/v1/skills?page=-1", "/v1/skills?limit=101", "/v1/skills?q=x",
    "/v1/skills?page=1&q=tdd", "/v1/skills?page=1&page=0", "/v1/skills?target=other"]) {
    assert.equal((await f.request(path, token)).status, 400, path);
  }
  assert.equal(f.calls.length, 0);
});

test("a single live lookup is shared by normalized requests and source totals include every page", async (t) => {
  const f = await fixture(t);
  const { token } = await f.enroll();
  assert.equal((await f.request("/v1/skills?q=hello%20%20world", token)).status, 200);
  assert.equal((await f.request("/v1/skills?q=hello%20world", token)).status, 200);
  const page = await f.request("/v1/skill-sources/MattPocock/Skills?limit=1", token);
  assert.deepEqual(page.body, {
    source, skillCount: 2, totalInstalls: 45, stars: 100,
    skills: [first], page: 0, hasMore: true, stale: false,
  });
  const next = await f.request("/v1/skill-sources/mattpocock/skills?limit=1&page=1", token);
  assert.deepEqual(next.body.skills, [second]);
  assert.equal(f.calls.length, 4);
  assert.equal(f.tokenReads(), 3);
});

test("the upstream budget covers each source page and permits cached reads after a live limit", async (t) => {
  const f = await fixture(t, {
    upstream: { maximum: 2, milliseconds: minute }, live: { maximum: 1, milliseconds: minute },
  });
  const { token } = await f.enroll();
  const { token: other } = await f.enroll();
  assert.equal((await f.request("/v1/skills", token)).status, 200);
  assert.equal((await f.request("/v1/skills?q=testing", token)).status, 429);
  assert.equal((await f.request("/v1/skills", token)).status, 200);
  assert.equal((await f.request("/v1/skill-sources/mattpocock/skills", other)).status, 429);
  assert.equal(f.calls.length, 2);
  f.advance(minute);
  assert.equal((await f.request("/v1/skill-sources/mattpocock/skills", other)).status, 200);
});

test("an upstream 429 cools all instances while preserving a stale snapshot", async (t) => {
  let fails = false;
  const f = await fixture(t, {}, () => fails
    ? new Response(null, { status: 429, headers: { "Retry-After": "180" } })
    : Response.json({ data: [first], pagination: { page: 0, hasMore: true, total: 10 } }));
  const { token } = await f.enroll();
  assert.equal((await f.request("/v1/skills", token)).status, 200);
  f.advance(5 * minute + 1);
  fails = true;
  const stale = await f.request("/v1/skills", token);
  assert.equal(stale.body.stale, true);
  assert.equal(stale.body.retryAfterSeconds, 180);
  const rejected = await f.request("/v1/skills?q=other", token, { other: true });
  assert.equal(rejected.status, 429);
  assert.equal(rejected.headers.get("retry-after"), "180");
  assert.equal(f.calls.length, 2);
});

test("concurrent refreshes fetch once and a fenced-out owner cannot publish", async (t) => {
  let entered!: () => void;
  let release!: () => void;
  const pending = new Promise<void>((resolve) => { entered = resolve; });
  const blocked = new Promise<void>((resolve) => { release = resolve; });
  const f = await fixture(t, {}, async () => {
    entered();
    await blocked;
    return Response.json({ data: [first], pagination: { page: 0, hasMore: true, total: 10 } });
  });
  const { token } = await f.enroll();
  const refreshing = f.request("/v1/skills", token);
  await pending;
  const converging = await f.request("/v1/skills", token, { other: true });
  assert.equal(converging.status, 503);
  assert.equal(converging.body.error, "catalog_refreshing");
  release();
  assert.equal((await refreshing).status, 200);
  assert.equal(f.calls.length, 1);

  assert.equal(await f.store.claim("test", "old", f.now(), 5), true);
  f.advance(6);
  assert.equal(await f.replica.claim("test", "new", f.now(), 5), true);
  assert.equal(await f.store.publish("test", "old", 1, f.now(), 10), false);
  await f.store.release("test", "old");
  assert.equal(await f.replica.publish("test", "new", 2, f.now(), 10), true);
});

test("rolling admission is atomic across independent database connections", async (t) => {
  const f = await fixture(t);
  const limits = { maximum: 3, milliseconds: minute };
  const permits = await Promise.all(Array.from({ length: 12 }, (_, index) =>
    (index % 2 ? f.store : f.replica).reserve("concurrent", limits, f.now())));
  assert.equal(permits.filter((result) => result.allowed).length, 3);
  f.advance(minute - 1);
  assert.equal((await f.replica.reserve("concurrent", limits, f.now())).allowed, false);
  f.advance(1);
  assert.equal((await f.store.reserve("concurrent", limits, f.now())).allowed, true);
});
