import { createHash, randomUUID } from "node:crypto";
import { sourceIndexKey, Store, type Snapshot, type Window } from "./store.ts";

const minute = 60_000;
const upstreamScope = "upstream:skills";
const githubScope = "upstream:github";
const requestTimeout = 5_000;
const refreshTimeout = 50_000;
const responseLimit = 2 * 1024 * 1024;
const sourceIndexSize = 40;
const sourceIndexPageSize = 250;
const sourceIndexPages = 4;
const sourceIndexTtl = 3 * 24 * 60 * minute;

export const defaults = {
  enrollment: { maximum: 5, milliseconds: 60 * minute },
  ingress: { maximum: 120, milliseconds: minute },
  live: { maximum: 10, milliseconds: minute },
  upstream: { maximum: 480, milliseconds: minute },
  github: { maximum: 45, milliseconds: 60 * minute },
};

export type Limits = typeof defaults;
export type Log = (event: string, fields?: Record<string, number | string>) => void;
export type Skill = {
  id: string;
  source: string;
  slug: string;
  name: string;
  installs: number;
  url: string;
};
type SourceSummary = {
  source: string;
  skillCount: number;
  totalInstalls: number;
  stars: number | null;
};

export function repositorySource(source: string): boolean {
  const [owner, repo, extra] = source.split("/");
  return extra === undefined && /^[a-z\d][a-z\d-]{0,38}$/i.test(owner)
    && /^[a-z\d_.-]{1,100}$/i.test(repo ?? "") && repo !== "." && repo !== "..";
}

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly retryAt: number | undefined;

  constructor(status: number, code: string, retryAt?: number) {
    super(code);
    this.status = status;
    this.code = code;
    this.retryAt = retryAt;
  }
}

export async function admit(
  store: Store, scope: string, rule: Window, now: number, log: Log,
) {
  const permit = await store.reserve(scope, rule, now);
  if (!permit.allowed) {
    log("quota_rejected", { tier: scope.split(":")[0] });
    throw new ApiError(429, "rate_limited", permit.retryAt);
  }
}

function unavailable() {
  return new ApiError(503, "catalog_unavailable");
}

function object(data: unknown): Record<string, unknown> {
  if (!data || typeof data !== "object" || Array.isArray(data)) throw unavailable();
  return data as Record<string, unknown>;
}

function count(value: unknown): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) throw unavailable();
  return value;
}

function field(value: unknown, length: number): string {
  if (typeof value !== "string" || !value.trim() || value.length > length) throw unavailable();
  return value;
}

function listing(body: unknown): Skill[] {
  const { data } = object(body);
  if (!Array.isArray(data) || data.length > 500) throw unavailable();
  return data.map((item) => {
    const row = object(item);
    const url = new URL(field(row.url, 1024));
    if (url.protocol !== "https:" || !["skills.sh", "www.skills.sh"].includes(url.host)
      || url.username || url.password) throw unavailable();
    return {
      id: field(row.id, 512), source: field(row.source, 256),
      slug: field(row.slug, 256), name: field(row.name, 256),
      installs: count(row.installs), url: url.href,
    };
  });
}

function retryAt(value: string | null, now: number) {
  if (value && /^\d{1,8}$/.test(value)) return now + Math.max(1000, Number(value) * 1000);
  const date = value === null ? NaN : Date.parse(value);
  return Number.isNaN(date) ? now + minute : Math.max(now + 1000, date);
}

async function readJson(response: Response): Promise<unknown> {
  if (!response.body) throw unavailable();
  const reader = response.body.getReader();
  const parts: Uint8Array[] = [];
  let size = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > responseLimit) {
        await reader.cancel();
        throw unavailable();
      }
      parts.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  return JSON.parse(Buffer.concat(parts, size).toString("utf8"));
}

export type CatalogOptions = {
  store: Store;
  now: () => number;
  fetch: (input: URL, init: RequestInit) => Promise<Response>;
  upstreamToken: () => Promise<string>;
  githubToken?: string;
  limits: Limits;
  log: Log;
};

export function createCatalog(opts: CatalogOptions) {
  const { store, now, limits, log } = opts;

  async function cache<T>(
    key: string, ttl: number, load: (deadline: number) => Promise<T>,
    installation?: string,
    timeout = refreshTimeout,
    refreshRequestedAt?: number,
  ): Promise<{ snapshot: Snapshot<T>; stale: boolean; retryAfterSeconds?: number }> {
    const isFresh = (snapshot: Snapshot<T>) =>
      snapshot.storedAt + ttl > now()
      && (refreshRequestedAt === undefined || snapshot.storedAt >= refreshRequestedAt);
    let previous = await store.read<T>(key);
    if (previous && isFresh(previous)) {
      log("catalog_cache_hit");
      return { snapshot: previous, stale: false };
    }
    const holder = randomUUID();
    const deadline = now() + timeout;
    if (!await store.claim(key, holder, now(), timeout)) {
      if (previous) return { snapshot: previous, stale: true };
      throw new ApiError(503, "catalog_refreshing", now() + 2000);
    }
    try {
      previous = await store.read<T>(key) ?? previous;
      if (previous && isFresh(previous)) return { snapshot: previous, stale: false };
      if (installation) await admit(store, "live:" + installation, limits.live, now(), log);
      const value = await load(deadline);
      const storedAt = now();
      if (!await store.publish(key, holder, value, storedAt, ttl)) throw unavailable();
      return { snapshot: { value, storedAt, freshUntil: storedAt + ttl }, stale: false };
    } catch (error) {
      if (previous) {
        log("catalog_cache_stale");
        const retryAfterSeconds = error instanceof ApiError && error.retryAt !== undefined
          ? Math.max(1, Math.ceil((error.retryAt - now()) / 1000)) : undefined;
        return { snapshot: previous, stale: true, retryAfterSeconds };
      }
      throw error;
    } finally {
      try {
        await store.release(key, holder);
      } catch {
        log("catalog_lease_release_failed");
      }
    }
  }

  async function get(
    origin: "skills" | "github", url: URL, headers: Headers, deadline: number,
  ): Promise<unknown> {
    const scope = origin === "skills" ? upstreamScope : githubScope;
    if (deadline <= now()) throw unavailable();
    await admit(store, scope, origin === "skills" ? limits.upstream : limits.github, now(), log);
    const timeout = Math.min(requestTimeout, deadline - now());
    if (timeout <= 0) throw unavailable();
    log("catalog_upstream_request", { origin });
    const response = await opts.fetch(url, {
      headers, redirect: "error", signal: AbortSignal.timeout(timeout),
    });
    if (response.status === 429 || (origin === "github" && response.status === 403)) {
      const next = retryAt(response.headers.get("retry-after"), now());
      await store.delay(scope, next);
      log("catalog_upstream_rate_limited", { origin });
      await response.body?.cancel();
      throw new ApiError(429, "upstream_rate_limited", next);
    }
    if (!response.ok) {
      log("catalog_upstream_rejected", { origin, status: response.status });
      await response.body?.cancel();
      throw unavailable();
    }
    return readJson(response);
  }

  async function skillQuery(path: string, params: URLSearchParams, deadline: number) {
    const url = new URL("/api/v1/skills" + path, "https://skills.sh");
    url.search = params.toString();
    const token = await opts.upstreamToken();
    return get("skills", url, new Headers({ Authorization: "Bearer " + token }), deadline);
  }

  async function sourceSkills(upstreamSource: string, deadline: number) {
    const source = upstreamSource.toLowerCase();
    const skills = new Map<string, Skill>();
    const pageSize = 200;
    for (let index = 0; index < 20; index++) {
      const data = await skillQuery("", new URLSearchParams({
        source: upstreamSource, page: String(index), per_page: String(pageSize),
      }), deadline);
      const batch = listing(data);
      const pagination = object(object(data).pagination);
      if (pagination.page !== index || typeof pagination.hasMore !== "boolean"
        || batch.some((skill) => skill.source.toLowerCase() !== source)) throw unavailable();
      const previousSize = skills.size;
      for (const skill of batch) skills.set(skill.id, skill);
      if (!pagination.hasMore) {
        if (skills.size !== count(pagination.total)) throw unavailable();
        return [...skills.values()];
      }
      if (skills.size === previousSize) throw unavailable();
    }
    throw unavailable();
  }

  async function sourceSnapshot(upstreamSource: string, installation?: string, deadline = now() + refreshTimeout) {
    return cache("source:" + upstreamSource.toLowerCase(), 30 * minute,
      (expires) => sourceSkills(upstreamSource, Math.min(expires, deadline)), installation);
  }

  async function sourceStars(source: string, deadline: number) {
    try {
      const fetched = await cache("stars:" + source.toLowerCase(), 30 * minute, async (expires) => {
        const url = new URL("/repos/" + source, "https://api.github.com");
        const headers = new Headers({ Accept: "application/vnd.github+json", "User-Agent": "Sakti-Skills" });
        if (opts.githubToken) headers.set("Authorization", "Bearer " + opts.githubToken);
        return count(object(await get("github", url, headers, Math.min(expires, deadline))).stargazers_count);
      });
      return fetched.snapshot.value;
    } catch {
      log("catalog_stars_unavailable");
      return null;
    }
  }

  function summarize(source: string, skills: Skill[], stars: number | null): SourceSummary {
    return {
      source,
      skillCount: skills.length,
      totalInstalls: skills.reduce((total, skill) => total + skill.installs, 0),
      stars,
    };
  }

  return {
    async list(installation: string, query: string, page: number, limit: number) {
      const key = "skills:" + createHash("sha256").update(JSON.stringify([query, page, limit])).digest("hex");
      const result = await cache(key, query ? minute : 5 * minute, async (deadline) => {
        const body = query
          ? await skillQuery("/search", new URLSearchParams({ q: query, limit: String(limit) }), deadline)
          : await skillQuery("", new URLSearchParams({ page: String(page), per_page: String(limit) }), deadline);
        const skills = listing(body);
        if (query) return { skills, page: 0, hasMore: false, total: skills.length };
        const pagination = object(object(body).pagination);
        if (pagination.page !== page || typeof pagination.hasMore !== "boolean") throw unavailable();
        return { skills, page, hasMore: pagination.hasMore, total: count(pagination.total) };
      }, installation);
      return { ...result.snapshot.value, stale: result.stale, retryAfterSeconds: result.retryAfterSeconds };
    },

    async sources(query: string, page: number, limit: number) {
      const snapshot = await store.read<SourceSummary[]>(sourceIndexKey);
      if (!snapshot) throw new ApiError(503, "source_index_unavailable");
      const matches = snapshot.value.filter((source) => source.source.toLowerCase().includes(query.toLowerCase()));
      const start = page * limit;
      return {
        sources: matches.slice(start, start + limit), page, total: matches.length,
        hasMore: start + limit < matches.length, updatedAt: new Date(snapshot.storedAt).toISOString(),
        stale: snapshot.storedAt + sourceIndexTtl <= now(),
      };
    },

    async refreshSources(force = false) {
      return cache(sourceIndexKey, sourceIndexTtl, async (deadline) => {
        const candidates = new Map<string, { source: string; sampledInstalls: number }>();
        const seen = new Set<string>();
        for (let page = 0; page < sourceIndexPages; page++) {
          const body = await skillQuery("", new URLSearchParams({
            page: String(page), per_page: String(sourceIndexPageSize),
          }), deadline);
          const pagination = object(object(body).pagination);
          if (pagination.page !== page || typeof pagination.hasMore !== "boolean") throw unavailable();
          const earlierCount = seen.size;
          for (const skill of listing(body)) {
            if (seen.has(skill.id)) continue;
            seen.add(skill.id);
            if (!repositorySource(skill.source)) continue;
            const key = skill.source.toLowerCase();
            const candidate = candidates.get(key) ?? { source: skill.source, sampledInstalls: 0 };
            candidate.sampledInstalls += skill.installs;
            candidates.set(key, candidate);
          }
          if (!pagination.hasMore) break;
          if (seen.size === earlierCount) throw unavailable();
        }
        if (!candidates.size) throw unavailable();
        const sources = [...candidates.values()]
          .sort((a, b) => b.sampledInstalls - a.sampledInstalls || a.source.localeCompare(b.source))
          .slice(0, sourceIndexSize);
        const summaries: SourceSummary[] = [];
        for (let start = 0; start < sources.length; start += 4) {
          const batch = await Promise.all(sources.slice(start, start + 4).map(async ({ source }) => {
            const result = await sourceSnapshot(source, undefined, deadline);
            if (result.stale) throw unavailable();
            return summarize(source, result.snapshot.value, await sourceStars(source, deadline));
          }));
          summaries.push(...batch);
        }
        return summaries.sort((a, b) => b.totalInstalls - a.totalInstalls || a.source.localeCompare(b.source));
      }, undefined, 120_000, force ? now() : undefined);
    },

    async source(installation: string, owner: string, repo: string, page: number, limit: number) {
      const upstreamSource = owner + "/" + repo;
      const source = upstreamSource.toLowerCase();
      const result = await sourceSnapshot(upstreamSource, installation);
      const all = result.snapshot.value;
      const stars = await sourceStars(source, now() + refreshTimeout);
      const start = page * limit;
      return {
        ...summarize(source, all, stars),
        skills: all.slice(start, start + limit), page, hasMore: start + limit < all.length,
        stale: result.stale, retryAfterSeconds: result.retryAfterSeconds,
      };
    },
  };
}
