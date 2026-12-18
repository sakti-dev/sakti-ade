import { hostOrigin } from "~/shared/host/host-connection";

export type CatalogSkill = {
  id: string;
  source: string;
  slug: string;
  name: string;
  installs: number;
};
export type CatalogSource = {
  source: string;
  skillCount: number;
  totalInstalls: number;
  stars: number | null;
};
export type InstalledSkill = Omit<CatalogSkill, "installs" | "source"> & {
  source: string | null;
  enabled: boolean;
};
export type Page<T> = { items: T[]; hasMore: boolean; stale: boolean };
export type CatalogView = "all" | "sources";
type ObjectValue = Record<string, unknown>;

function record(value: unknown): value is ObjectValue {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function fields(value: unknown): value is Pick<CatalogSkill, "id" | "source" | "slug" | "name"> {
  return (
    record(value) &&
    typeof value.id === "string" &&
    typeof value.source === "string" &&
    typeof value.slug === "string" &&
    typeof value.name === "string"
  );
}
function skill(value: unknown): value is CatalogSkill {
  return fields(value) && "installs" in value && typeof value.installs === "number";
}
function source(value: unknown): value is CatalogSource {
  return (
    record(value) &&
    typeof value.source === "string" &&
    typeof value.skillCount === "number" &&
    typeof value.totalInstalls === "number" &&
    (value.stars === null || typeof value.stars === "number")
  );
}
function installed(value: unknown): value is InstalledSkill {
  return (
    record(value) &&
    typeof value.id === "string" &&
    (typeof value.source === "string" || value.source === null) &&
    typeof value.slug === "string" &&
    typeof value.name === "string" &&
    typeof value.enabled === "boolean"
  );
}

const errors: Record<string, string> = {
  catalog_unavailable: "Skills catalog unavailable.",
  skill_install_busy: "An installation is already in progress.",
  skill_not_found: "This skill could not be found in its repository.",
  skill_ambiguous: "The repository contains multiple skills matching this name.",
  skill_files_invalid: "This skill contains unsupported files.",
  skill_download_failed: "Could not download the skill repository.",
  store_unavailable: "Could not open local skills storage.",
};

async function request(path: string, init: RequestInit): Promise<unknown> {
  let response: Response;
  let payload: unknown;
  try {
    response = await fetch(hostOrigin + "/v1/skills/" + path, { ...init, cache: "no-store" });
    payload = await response.json();
  } catch {
    throw new Error("Could not reach the Skills service.");
  }
  if (response.ok) return payload;
  if (response.status === 429 && record(payload) && typeof payload.retryAfterSeconds === "number") {
    throw new Error(`Catalog limit reached. Try again in ${payload.retryAfterSeconds}s.`);
  }
  const code = record(payload) && typeof payload.code === "string" ? payload.code : "";
  throw new Error(errors[code] ?? "Could not complete the Skills request.");
}

function parsePage<T>(
  data: unknown,
  field: string,
  valid: (value: unknown) => value is T,
): Page<T> {
  const items = record(data) ? data[field] : undefined;
  if (
    !record(data) ||
    !Array.isArray(items) ||
    !items.every(valid) ||
    typeof data.hasMore !== "boolean" ||
    typeof data.stale !== "boolean"
  ) {
    throw new Error("Invalid Skills catalog response.");
  }
  return { items, hasMore: data.hasMore, stale: data.stale };
}

export async function loadCatalog(
  view: CatalogView,
  query: string,
  page: number,
  signal: AbortSignal,
) {
  const params = "?page=" + page + (query ? "&q=" + encodeURIComponent(query) : "");
  if (view === "sources") {
    return {
      view,
      ...parsePage(await request("catalog/sources" + params, { signal }), "sources", source),
    } as const;
  }
  return {
    view,
    ...parsePage(await request("catalog" + params, { signal }), "skills", skill),
  } as const;
}

export async function loadSource(id: string, page: number, signal: AbortSignal) {
  const path = id.split("/").map(encodeURIComponent).join("/");
  return parsePage(
    await request(`catalog/sources/${path}?page=${page}`, { signal }),
    "skills",
    skill,
  );
}

export async function listInstalled(kind: "managed" | "local", signal: AbortSignal) {
  const data = await request(kind, { signal });
  if (!record(data) || !Array.isArray(data.skills) || !data.skills.every(installed)) {
    throw new Error("Invalid installed skills response.");
  }
  return data.skills;
}

export async function installSkill(item: CatalogSkill) {
  return mutate("managed", "POST", { source: item.source, slug: item.slug });
}

export async function setSkillEnabled(id: string, enabled: boolean) {
  const kind = /^[a-f0-9]{64}$/.test(id) ? "local" : "managed";
  return mutate(kind + "/" + encodeURIComponent(id), "PUT", { enabled });
}

async function mutate(path: string, method: string, body: object) {
  const result = await request(path, {
    method,
    headers: { "content-type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!installed(result)) throw new Error("Invalid installed skill response.");
  return result;
}
