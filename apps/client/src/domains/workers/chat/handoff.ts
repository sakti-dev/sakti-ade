import { bounded, nonblank, record, uuid } from "~/domains/mission/wire";
import {
  readReferences,
  type ReferenceScope,
  type Reference,
  type ReferenceVersion,
} from "~/domains/mission/specify/references";
import type { WorkerTarget } from "./wire";

type PinnedReference = Reference & { version: ReferenceVersion };

export type Assignment = {
  title: string;
  objective: string;
  project_id: string;
  depends_on: string[];
  requirements: { constraints: string[]; acceptance_criteria: string[] };
  specification_revision: number;
  specification: string;
  project_scope: string | null;
  references: PinnedReference[];
};

function strings(value: unknown, limit: number): value is string[] {
  return (
    Array.isArray(value) && value.length <= 128 && value.every((item) => nonblank(item, limit))
  );
}

export function workerHandoff(
  value: unknown,
  target: WorkerTarget,
  projects: ReferenceScope["projects"],
): Assignment | null {
  if (
    !record(value) ||
    value.mission_id !== target.mission ||
    value.build_id !== target.build ||
    value.slice_id !== target.slice ||
    value.attempt_id !== target.attempt
  )
    throw new Error("Invalid Worker handoff identity");
  const item = value.handoff;
  if (item === null) return null;
  if (
    !record(item) ||
    !nonblank(item.title, 128) ||
    !nonblank(item.objective, 2048) ||
    !uuid(item.project_id) ||
    !projects.some(({ project_id }) => project_id === item.project_id) ||
    !strings(item.depends_on, 64) ||
    !record(item.requirements) ||
    !strings(item.requirements.constraints, 8192) ||
    !strings(item.requirements.acceptance_criteria, 8192) ||
    typeof item.specification_revision !== "number" ||
    !Number.isSafeInteger(item.specification_revision) ||
    item.specification_revision < 1 ||
    !bounded(item.specification, 64 * 1024) ||
    !(item.project_scope === null || bounded(item.project_scope, 64 * 1024))
  )
    throw new Error("Invalid Worker handoff");
  const references = readReferences(item, { mission_id: target.mission, projects });
  if (!references || !references.every((ref): ref is PinnedReference => !!ref.version))
    throw new Error("Invalid Worker references");
  return {
    title: item.title,
    objective: item.objective,
    project_id: item.project_id,
    depends_on: item.depends_on,
    requirements: {
      constraints: item.requirements.constraints,
      acceptance_criteria: item.requirements.acceptance_criteria,
    },
    specification_revision: item.specification_revision,
    specification: item.specification,
    project_scope: item.project_scope,
    references,
  };
}
