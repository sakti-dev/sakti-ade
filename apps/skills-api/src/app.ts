import { createHash, createHmac, randomBytes, randomUUID } from "node:crypto";
import { isIP } from "node:net";
import { Elysia } from "elysia";
import { admit, ApiError, createCatalog, repositorySource, type CatalogOptions } from "./catalog.ts";

const privateHeaders = { "Cache-Control": "private, no-store" };
const tokenPattern = /^Bearer (sakti_install_[A-Za-z0-9_-]{43})$/i;
const digest = (token: string) => createHash("sha256").update(token).digest("hex");
const badRequest = () => new ApiError(400, "invalid_request");

type Options = CatalogOptions & {
  clientAddress: (request: Request) => string | null;
  addressKey: string;
};

function parsePage(request: Request, search: "none" | "first-page" | "paginated") {
  const params = new URL(request.url).searchParams;
  for (const key of params.keys()) {
    if (!["page", "limit", ...(search !== "none" ? ["q"] : [])].includes(key)
      || params.getAll(key).length !== 1) throw badRequest();
  }
  const pageParameter = params.get("page") ?? "0";
  const limitParameter = params.get("limit") ?? "25";
  if (!/^\d{1,5}$/.test(pageParameter) || !/^\d{1,3}$/.test(limitParameter)) throw badRequest();
  const page = Number(pageParameter);
  const limit = Number(limitParameter);
  const query = (params.get("q") ?? "").trim().replace(/\s+/g, " ");
  if (page > 3999 || limit < 1 || limit > 100
    || (params.has("q") && (query.length < 2 || query.length > 128
      || (search === "first-page" && page !== 0)))) throw badRequest();
  return { page, limit, query };
}

function json(value: unknown, status = 200) {
  return Response.json(value, { status, headers: privateHeaders });
}

export function createApp(options: Options | (() => Options), report: CatalogOptions["log"] = () => {}) {
  const getOptions = typeof options === "function" ? options : () => options;
  let dependencies: { opts: Options; catalog: ReturnType<typeof createCatalog> } | undefined;

  async function respond(route: (context: NonNullable<typeof dependencies>) => Promise<Response>) {
    try {
      if (!dependencies) {
        const opts = getOptions();
        dependencies = { opts, catalog: createCatalog(opts) };
      }
      return await route(dependencies);
    } catch (error) {
      const failure = error instanceof ApiError ? error : new ApiError(503, "catalog_unavailable");
      const { log, now } = dependencies?.opts ?? { log: report, now: Date.now };
      if (failure.status >= 500) log("catalog_request_unavailable", { code: failure.code });
      const response = json({ error: failure.code }, failure.status);
      if (failure.retryAt !== undefined) {
        response.headers.set("Retry-After", String(Math.max(1, Math.ceil((failure.retryAt - now()) / 1000))));
      }
      return response;
    }
  }

  async function authorize(request: Request, { store, limits, now, log }: Options) {
    const token = tokenPattern.exec(request.headers.get("authorization") ?? "")?.[1];
    const installation = token && await store.authenticate(digest(token));
    if (!installation) throw new ApiError(401, "installation_required");
    await admit(store, "ingress:" + installation, limits.ingress, now(), log);
    return installation;
  }

  return new Elysia()
    .post("/v1/installations", ({ request }) => respond(async ({ opts }) => {
      const { store, now, limits, log } = opts;
      const address = opts.clientAddress(request);
      if (!address || !isIP(address)) throw new ApiError(503, "enrollment_unavailable");
      // Quota keys use an HMAC so a raw address is never persisted.
      const addressId = createHmac("sha256", opts.addressKey).update(address).digest("hex");
      await admit(store, "enrollment:" + addressId, limits.enrollment, now(), log);
      const installationId = randomUUID();
      const token = "sakti_install_" + randomBytes(32).toString("base64url");
      await store.enroll(installationId, digest(token), now());
      log("installation_enrolled");
      return json({ installationId, token }, 201);
    }))
    .get("/v1/skills", ({ request }) => respond(async ({ opts, catalog }) => {
      const installation = await authorize(request, opts);
      const { query, page, limit } = parsePage(request, "first-page");
      return json(await catalog.list(installation, query, page, limit));
    }))
    .get("/v1/skill-sources", ({ request }) => respond(async ({ opts, catalog }) => {
      await authorize(request, opts);
      const { query, page, limit } = parsePage(request, "paginated");
      return json(await catalog.sources(query, page, limit));
    }))
    .get("/v1/skill-sources/:owner/:repo", ({ request, params }) => respond(async ({ opts, catalog }) => {
      const installation = await authorize(request, opts);
      const { owner, repo } = params;
      if (owner.includes("/") || repo.includes("/") || !repositorySource(owner + "/" + repo)) {
        throw badRequest();
      }
      const { page, limit } = parsePage(request, "none");
      return json(await catalog.source(installation, owner, repo, page, limit));
    }));
}
