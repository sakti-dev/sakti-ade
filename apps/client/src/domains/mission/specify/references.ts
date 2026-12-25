import { signal } from "nsh";
import type { VerificationCheckSnapshot } from "~/contracts/specify";
import { bounded, bytes, nonblank, record } from "../wire";
import type { Scope } from "./wire";

export type ReferenceScope = Pick<Scope, "mission_id"> & {
  projects: readonly Pick<Scope["projects"][number], "project_id" | "name">[];
};

export type ReferenceVersion =
  | { kind: "git"; commit: string }
  | { kind: "snapshot"; sha256: string };

export type Reference = {
  id: string;
  source: { kind: "project"; project_id: string; path: string } | { kind: "mission"; name: string };
  purpose: "acceptance_criteria" | "implementation_plan" | "context";
  text: string;
  version?: ReferenceVersion;
};

export function referenceVersion(value: unknown): value is ReferenceVersion {
  return (
    record(value) &&
    ((value.kind === "git" &&
      typeof value.commit === "string" &&
      /^(?:[a-f0-9]{40}|[a-f0-9]{64})$/.test(value.commit)) ||
      (value.kind === "snapshot" &&
        typeof value.sha256 === "string" &&
        /^[a-f0-9]{64}$/.test(value.sha256)))
  );
}

export function readReferences(value: unknown, scope: ReferenceScope): Reference[] | null {
  if (!record(value) || !Array.isArray(value.references) || value.references.length > 8)
    return null;
  if (bytes(JSON.stringify(value.references)) > 32 * 1024) return null;
  const ids = new Set<string>();
  const isProject = (id: unknown) => scope.projects.some((project) => project.project_id === id);
  const references = value.references;
  for (const item of references) {
    if (
      !record(item) ||
      typeof item.id !== "string" ||
      !/^[A-Za-z0-9_-]{1,64}$/.test(item.id) ||
      ids.has(item.id) ||
      !bounded(item.text, 16 * 1024) ||
      item.text.includes("\0") ||
      (item.version !== undefined && !referenceVersion(item.version)) ||
      (item.purpose !== "acceptance_criteria" &&
        item.purpose !== "implementation_plan" &&
        item.purpose !== "context") ||
      !record(item.source)
    )
      return null;
    if (item.source.kind === "project") {
      if (!isProject(item.source.project_id) || !nonblank(item.source.path, 512)) return null;
    } else if (item.source.kind !== "mission" || !nonblank(item.source.name, 128)) return null;
    ids.add(item.id);
  }
  return references as Reference[];
}

export type ReviewedDocuments = {
  items: Reference[];
  check?: VerificationCheckSnapshot;
};

export function readReviewedDocuments(
  value: unknown,
  scope: ReferenceScope,
): ReviewedDocuments | null {
  if (!record(value)) return null;
  const items = readReferences(value, scope);
  if (!items) return null;
  const check = value.verification_check_snapshot;
  if (check === undefined) return { items };
  if (
    !record(check) ||
    typeof check.project_id !== "string" ||
    !scope.projects.some((project) => project.project_id === check.project_id) ||
    !nonblank(check.path, 256) ||
    !check.path.split("/").every((part) => /^[A-Za-z0-9_-][A-Za-z0-9._-]*$/.test(part)) ||
    typeof check.sha256 !== "string" ||
    !/^[a-f0-9]{64}$/.test(check.sha256) ||
    !nonblank(check.text, 16 * 1024) ||
    check.text.includes("\0")
  )
    return null;
  return {
    items,
    check: {
      project_id: check.project_id,
      path: check.path,
      sha256: check.sha256,
      text: check.text,
    },
  };
}

export function useSpecificationReferences(
  fetchReferences: (
    scope: ReferenceScope,
    revision: number,
    signal: AbortSignal,
  ) => Promise<ReviewedDocuments>,
  lifetime: AbortSignal,
) {
  const state = signal<
    ({ revision: number; failed?: boolean } & Partial<ReviewedDocuments>) | null
  >(null);
  async function load(scope: ReferenceScope, revision: number) {
    if (!revision || lifetime.aborted) return;
    const prior = state();
    if (prior?.revision === revision && !prior.failed) return;
    const request = { revision };
    state.set(request);
    try {
      const documents = await fetchReferences(scope, revision, lifetime);
      if (!lifetime.aborted && state() === request) state.set({ revision, ...documents });
    } catch {
      if (!lifetime.aborted && state() === request) state.set({ revision, failed: true });
    }
  }
  return { state, load };
}
