import { hostOrigin } from "~/shared/host/host-connection";

export const scopeLimit = 8;
export const isProjectId = (value: unknown): value is string =>
  typeof value === "string" &&
  /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/.test(value);

export interface Project {
  project_id: string;
  name: string;
  root_path: string;
}

export function object(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function isProject(value: unknown): value is Project {
  return (
    object(value) &&
    isProjectId(value.project_id) &&
    typeof value.name === "string" &&
    value.name.length > 0 &&
    typeof value.root_path === "string" &&
    value.root_path.startsWith("/") &&
    !value.root_path.includes("\0")
  );
}

const endpoint = hostOrigin + "/v1/projects";
function request(signal: AbortSignal): RequestInit {
  return {
    cache: "no-store",
    redirect: "error",
    signal: AbortSignal.any([signal, AbortSignal.timeout(5000)]),
  };
}

export async function listProjects(signal: AbortSignal): Promise<Project[]> {
  const response = await fetch(endpoint, request(signal));
  if (response.status !== 200) throw new Error("Registry unavailable");
  const body: unknown = await response.json();
  if (
    !object(body) ||
    !Array.isArray(body.projects) ||
    !body.projects.every(isProject) ||
    new Set(body.projects.map((project) => project.project_id)).size !== body.projects.length
  ) {
    throw new Error("Invalid registry");
  }
  return body.projects;
}

type Registration =
  | { project: Project; existing: boolean }
  | { code: "invalid_request" | "invalid_checkout" | "store_unavailable" };

export async function registerProject(path: string, signal: AbortSignal): Promise<Registration> {
  const response = await fetch(endpoint, {
    ...request(signal),
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ path }),
  });
  const body: unknown = await response.json();
  if ((response.status === 201 || response.status === 200) && isProject(body)) {
    return { project: body, existing: response.status === 200 };
  }
  if (object(body)) {
    if (response.status === 422 && body.code === "invalid_checkout") return { code: body.code };
    if (response.status === 400 && body.code === "invalid_request") return { code: body.code };
    if (response.status === 503 && body.code === "store_unavailable") return { code: body.code };
  }
  throw new Error("Could not confirm registration");
}

export async function cloneProject(
  url: string,
  destination: string,
  signal: AbortSignal,
): Promise<Registration | { code: "destination_exists" | "clone_failed" }> {
  const response = await fetch(endpoint + "/clone", {
    ...request(signal),
    signal: AbortSignal.any([signal, AbortSignal.timeout(190_000)]),
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ url, destination }),
  });
  const body: unknown = await response.json();
  if ((response.status === 201 || response.status === 200) && isProject(body))
    return { project: body, existing: response.status === 200 };
  if (object(body)) {
    const code = body.code;
    if (
      code === "invalid_request" ||
      code === "invalid_checkout" ||
      code === "destination_exists" ||
      code === "clone_failed" ||
      code === "store_unavailable"
    )
      return { code };
  }
  throw new Error("Could not confirm clone");
}
