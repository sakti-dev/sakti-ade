import { list, record, uuid } from "~/domains/mission/wire";

const stages = ["integrated", "staged", "unstaged", "untracked"] as const;
type Stage = (typeof stages)[number];
const marks = {
  added: "A",
  modified: "M",
  deleted: "D",
  type_changed: "T",
  unmerged: "U",
  other: "·",
} as const;

type Content =
  | { kind: "text"; patch: string; truncated: boolean }
  | { kind: "binary" | "unavailable" };
interface Entry {
  path: string;
  path_hex: string;
  kind: keyof typeof marks;
  content: Content;
}
interface Section {
  entries: Entry[];
  incomplete: boolean;
}
type Diff = Record<Stage, Section>;
interface Project {
  project_id: string;
  name: string;
  status: "ready" | "not_ready" | "unavailable";
  changes: Diff | null;
  workers: { attempt_id: string; title: string; changes: Diff | null }[];
}

export interface ChangeVariant {
  id: string;
  title: string;
  status: string;
  worker: boolean;
  content: Content;
}
export interface MissionChange {
  id: string;
  path: string;
  project: string;
  mark: string;
  variants: ChangeVariant[];
  group: "Integrated" | "In progress";
}
export interface ProjectChanges {
  id: string;
  name: string;
  status: Project["status"];
  files: MissionChange[];
  incomplete: boolean;
}

function entry(x: unknown): x is Entry {
  return (
    record(x) &&
    typeof x.path === "string" &&
    x.path.length > 0 &&
    x.path.length <= 4096 &&
    typeof x.path_hex === "string" &&
    x.path_hex.length <= 8192 &&
    /^(?:[0-9a-f]{2})+$/.test(x.path_hex) &&
    typeof x.kind === "string" &&
    Object.hasOwn(marks, x.kind) &&
    record(x.content) &&
    (x.content.kind === "binary" ||
      x.content.kind === "unavailable" ||
      (x.content.kind === "text" &&
        typeof x.content.patch === "string" &&
        x.content.patch.length <= 32768 &&
        typeof x.content.truncated === "boolean"))
  );
}
function diff(x: unknown): x is Diff | null {
  return (
    x === null ||
    (record(x) &&
      stages.every((stage) => {
        const section = x[stage];
        return (
          record(section) &&
          typeof section.incomplete === "boolean" &&
          list(section.entries, 512, entry)
        );
      }))
  );
}

export function checkoutChanges(value: unknown) {
  if (!diff(value) || !value) throw new Error("Invalid Project changes");
  const sections = ["staged", "unstaged", "untracked"] as const;
  return {
    incomplete: sections.some((stage) => value[stage].incomplete),
    entries: sections.flatMap((stage) =>
      value[stage].entries.map((entry) => ({
        key: stage + ":" + entry.path_hex,
        path: entry.path,
        stage: stage === "staged" ? ("staged" as const) : ("unstaged" as const),
        status: marks[entry.kind],
        patch: entry.content.kind === "text" ? entry.content.patch : "",
        notice:
          entry.content.kind === "binary"
            ? "Binary file."
            : entry.content.kind === "unavailable"
              ? "Diff preview unavailable."
              : entry.content.kind === "text" && entry.content.truncated
                ? "Diff preview truncated."
                : undefined,
      })),
    ),
  };
}
function project(x: unknown): x is Project {
  return (
    record(x) &&
    uuid(x.project_id) &&
    typeof x.name === "string" &&
    (x.status === "ready" || x.status === "not_ready" || x.status === "unavailable") &&
    diff(x.changes) &&
    Array.isArray(x.workers) &&
    x.workers.length <= 64 &&
    x.workers.every(
      (w: unknown) =>
        record(w) && uuid(w.attempt_id) && typeof w.title === "string" && diff(w.changes),
    )
  );
}

export function missionChanges(x: unknown, mission: string) {
  if (
    !record(x) ||
    x.mission_id !== mission ||
    typeof x.incomplete !== "boolean" ||
    !list(x.projects, 8, project)
  )
    throw new Error("Invalid Mission changes");
  const onboarding = x.workflow === "onboarding";
  const title = onboarding ? "Onboarding draft" : "Mission worktree";
  return {
    projects: x.projects.map((project) => projectChanges(project, title)),
    incomplete: x.incomplete,
    onboarding,
  };
}

export function onboardingChanges(value: unknown, mission: string): ProjectChanges[] {
  if (!diff(value) || !value) return [];
  return [
    projectChanges({
      project_id: mission,
      name: "Project setup",
      status: "ready",
      changes: value,
      workers: [],
    }),
  ];
}

function projectChanges(project: Project, title = "Mission worktree"): ProjectChanges {
  const files = new Map<string, MissionChange>();
  const sources = [
    { id: "mission", title, changes: project.changes, worker: false },
    ...project.workers.map((worker) => ({
      id: worker.attempt_id,
      title: worker.title,
      changes: worker.changes,
      worker: true,
    })),
  ];
  let incomplete = false;
  for (const source of sources) {
    if (!source.changes) {
      incomplete ||= source.worker;
      continue;
    }
    for (const stage of stages) {
      const section = source.changes[stage];
      incomplete ||= section.incomplete;
      const integrated = !source.worker && stage === "integrated";
      const status =
        stage === "integrated"
          ? integrated
            ? "Integrated"
            : "Committed"
          : stage === "staged"
            ? "Staged"
            : stage === "unstaged"
              ? "Unstaged"
              : "Untracked";
      for (const change of section.entries) {
        let file = files.get(change.path_hex);
        if (!file) {
          file = {
            id: project.project_id + ":" + change.path_hex,
            project: project.name,
            path: change.path,
            mark: marks[change.kind],
            variants: [],
            group: "Integrated",
          };
          files.set(change.path_hex, file);
        } else if (file.mark !== marks[change.kind]) {
          file.mark = "·";
        }
        if (!integrated) file.group = "In progress";
        file.variants.push({
          id: source.id + ":" + stage,
          title: source.title,
          status,
          worker: source.worker,
          content: change.content,
        });
      }
    }
  }
  return {
    id: project.project_id,
    name: project.name,
    status: project.status,
    incomplete,
    files: [...files.values()].sort((a, b) => a.path.localeCompare(b.path)),
  };
}

export function workerCount(file: MissionChange) {
  return new Set(file.variants.filter(({ worker }) => worker).map(({ id }) => id.split(":")[0]))
    .size;
}
