import { cleanup, effect, signal, untracked } from "nsh";
import { sliceId } from "~/domains/workers/chat/wire";
import { request } from "../api";
import { list, nonblank, record, uuid } from "../wire";

export interface SliceTodo {
  id: string;
  text: string;
  required: boolean;
  status: "pending" | "in_progress" | "done" | "skipped";
  reason?: string;
}

function isTodo(value: unknown): value is SliceTodo {
  return record(value) &&
    nonblank(value.id, 64) && nonblank(value.text, 256) &&
    typeof value.required === "boolean" &&
    ["pending", "in_progress", "done", "skipped"].includes(String(value.status)) &&
    (value.reason === undefined || nonblank(value.reason, 1024));
}

export interface WorkSlice {
  id: string;
  title: string;
  project_id: string;
  depends_on: string[];
  state: string;
  attempt: { attempt_id: string; error_code: string | null } | null;
  worker_blocker?: string | null;
  todos?: SliceTodo[];
}
type Graph = { build_id: string; graph_state: string; slices: WorkSlice[] };

function isSlice(x: unknown): x is WorkSlice {
  return (
    record(x) &&
    sliceId(x.id) &&
    nonblank(x.title, 128) &&
    uuid(x.project_id) &&
    list(x.depends_on, 32, sliceId) &&
    new Set(x.depends_on).size === x.depends_on.length &&
    typeof x.state === "string" &&
    /^[a-z_]{1,40}$/.test(x.state) &&
    (x.todos === undefined || list(x.todos, 32, isTodo)) &&
    (x.worker_blocker === undefined ||
      x.worker_blocker === null ||
      typeof x.worker_blocker === "string") &&
    (x.attempt === null ||
      (record(x.attempt) &&
        uuid(x.attempt.attempt_id) &&
        (x.attempt.error_code === null || typeof x.attempt.error_code === "string")))
  );
}

export function graphLayers<T extends { id: string; depends_on: string[] }>(
  slices: readonly T[],
): T[][] {
  const levels = new Map<string, number>();
  const children = new Map<string, T[]>();
  const remaining = new Map<string, number>();
  const ready: T[] = [];
  for (const slice of slices) {
    if (remaining.has(slice.id)) throw new Error("Duplicate Work Slice");
    remaining.set(slice.id, slice.depends_on.length);
    if (slice.depends_on.length === 0) ready.push(slice);
    for (const dependency of slice.depends_on) {
      const group = children.get(dependency) ?? [];
      group.push(slice);
      children.set(dependency, group);
    }
  }
  const layers: T[][] = [];
  for (let i = 0; i < ready.length; i++) {
    const slice = ready[i];
    const level = levels.get(slice.id) ?? 0;
    (layers[level] ??= []).push(slice);
    for (const next of children.get(slice.id) ?? []) {
      levels.set(next.id, Math.max(levels.get(next.id) ?? 0, level + 1));
      const count = (remaining.get(next.id) ?? 0) - 1;
      remaining.set(next.id, count);
      if (count === 0) ready.push(next);
    }
  }
  if (ready.length !== slices.length) throw new Error("Invalid Work Slice dependencies");
  return layers;
}

export function useWorkSlices(missionId: string, buildId: () => string | undefined) {
  const graph = signal<Graph | null>(null);
  const notice = signal("");
  let timer: ReturnType<typeof setTimeout> | undefined;
  let owner: AbortController | undefined;
  function stop() {
    clearTimeout(timer);
    owner?.abort();
  }
  cleanup(stop);

  effect(() => {
    const build = buildId();
    untracked(() => {
      stop();
      graph.set(null);
      notice.set("");
      if (!build) return;
      const life = new AbortController();
      owner = life;
      async function load() {
        try {
          const value = await request(
            "/v1/missions/" + missionId + "/work-slices",
            life.signal,
            [200],
          );
          if (life.signal.aborted) return;
          if (
            !record(value) ||
            !uuid(value.build_id) ||
            value.build_id !== build ||
            typeof value.graph_state !== "string" ||
            !list(value.slices, 4096, isSlice)
          )
            throw new Error("Invalid Work Slice graph");
          graphLayers(value.slices);
          graph.set({
            build_id: value.build_id,
            graph_state: value.graph_state,
            slices: value.slices,
          });
          notice.set("");
        } catch {
          if (!life.signal.aborted) notice.set("Could not refresh Work Slices.");
        } finally {
          if (!life.signal.aborted) timer = setTimeout(() => void load(), 2500);
        }
      }
      void load();
    });
  });
  return { graph, notice };
}

export function sliceStatus(slice: WorkSlice) {
  if (slice.worker_blocker === "leader_takeover" || slice.attempt?.error_code === "leader_takeover")
    return "Leader took over";
  if (slice.worker_blocker || slice.attempt?.error_code) return "Needs attention";
  switch (slice.state) {
    case "preparing":
      return "Preparing";
    case "prepared":
      return "Prepared";
    case "needs_attention":
      return "Needs attention";
    default:
      return slice.attempt ? "Attempt available" : "Waiting";
  }
}
