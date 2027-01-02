// Read-only orchestration preview: the immutable plan set a Leader submits for one
// specification revision. Authority lives with the Host; these decoders reject only
// structure this Client cannot render or approve safely.
import { agentId, bounded, list, nonblank, record, u32, uuid } from "../wire";
import { graphLayers } from "../work-slices/work-slices";

export type Mode = "seq" | "dag" | "max";
export const modes: readonly Mode[] = ["seq", "dag", "max"];
export const modeLabel: Record<Mode, string> = {
  seq: "Sequential",
  dag: "Parallel · DAG",
  max: "Max Parallel · Contract-First",
};

export interface AgentConfiguration {
  agent_id: string;
  model: string | null;
  options: Record<string, string>;
}

export type StepKind = "todo" | "work_slice" | "contract_freeze" | "verify";

export interface PlanStep {
  id: string;
  kind: StepKind;
  title: string;
  /** Absent on a checklist item, as the Host serializes a todo step. */
  depends_on?: string[] | null;
  project_id?: string | null;
  agent?: AgentConfiguration | null;
  summary?: string | null;
}

export interface PlanModes {
  seq: { builder: AgentConfiguration; steps: PlanStep[] };
  dag?: { steps: PlanStep[] } | null;
  max?: { steps: PlanStep[] } | null;
  omitted_reasons?: Partial<Record<"dag" | "max", string>> | null;
}

/** GET /v1/missions/{id}/orchestration/submission, or null when nothing is submitted. */
export interface OrchestrationSubmission {
  submission_id: string;
  revision: number;
  modes: PlanModes;
  source_turn_id: string;
  max_blocker?: string | null;
  /** Present once a Build authorization recorded this submission's mode. */
  approved_mode?: Mode | null;
}

export type PlanNodeKind = "builder" | "work_slice" | "contract_freeze" | "verify";

export interface PlanNode {
  id: string;
  kind: PlanNodeKind;
  title: string;
  role: string;
  agent: AgentConfiguration;
  depends_on: string[];
  todos: string[];
  project_id?: string;
  summary?: string;
}

export const isMode = (x: unknown): x is Mode => modes.includes(x as Mode);
const stepId = (x: unknown): x is string =>
  typeof x === "string" && /^[A-Za-z0-9_-]{1,64}$/.test(x);
const optional = (x: unknown) => x === undefined || x === null;

export function agentConfiguration(x: unknown): x is AgentConfiguration {
  return (
    record(x) &&
    agentId(x.agent_id) &&
    (x.model === null || nonblank(x.model, 256)) &&
    record(x.options) &&
    Object.keys(x.options).length <= 32 &&
    Object.entries(x.options).every(
      ([key, value]) => key.length > 0 && bounded(key, 64) && bounded(value, 256),
    )
  );
}

function step(x: unknown): x is PlanStep {
  const depends = x !== null && typeof x === "object" ? (x as { depends_on?: unknown }).depends_on : undefined;
  if (
    !record(x) ||
    !stepId(x.id) ||
    !nonblank(x.title, 128) ||
    (depends !== undefined &&
      depends !== null &&
      (!list(depends, 32, stepId) || new Set(depends).size !== depends.length))
  )
    return false;
  const count = depends == null ? 0 : (depends as unknown[]).length;
  switch (x.kind) {
    case "todo":
      return count === 0 && optional(x.project_id) && optional(x.agent);
    case "work_slice":
      return uuid(x.project_id) && agentConfiguration(x.agent) && optional(x.summary);
    case "contract_freeze":
      return (
        uuid(x.project_id) &&
        agentConfiguration(x.agent) &&
        typeof x.summary === "string" &&
        x.summary.trim().length > 0 &&
        count === 0
      );
    case "verify":
      return optional(x.project_id) && agentConfiguration(x.agent) && optional(x.summary);
    default:
      return false;
  }
}

function labelled(value: unknown, kinds: readonly StepKind[]): value is PlanStep[] {
  return (
    list(value, 64, step) &&
    value.every((item) => kinds.includes(item.kind)) &&
    new Set(value.map((item) => item.id)).size === value.length &&
    value.filter((item) => item.kind === "verify").length === 1
  );
}

function graph(value: readonly { id: string; depends_on?: string[] | null }[]) {
  try {
    graphLayers(value.map((item) => ({ id: item.id, depends_on: item.depends_on ?? [] })));
    return true;
  } catch {
    return false;
  }
}

function ancestors(value: readonly PlanStep[], of: PlanStep): Set<string> {
  const byId = new Map(value.map((item) => [item.id, item]));
  const seen = new Set<string>();
  const queue = [...(of.depends_on ?? [])];
  while (queue.length) {
    const id = queue.pop()!;
    if (seen.has(id)) continue;
    seen.add(id);
    for (const next of byId.get(id)?.depends_on ?? []) queue.push(next);
  }
  return seen;
}

function workflow(mode: "dag" | "max", value: PlanStep[]): boolean {
  const kinds: StepKind[] =
    mode === "max" ? ["work_slice", "contract_freeze", "verify"] : ["work_slice", "verify"];
  if (!labelled(value, kinds) || !graph(value)) return false;
  const workers = value.filter((item) => item.kind === "work_slice").length;
  const freezes = value.filter((item) => item.kind === "contract_freeze");
  if (workers < 1 || workers > 64 || (mode === "max" ? freezes.length < 1 : freezes.length > 0))
    return false;
  const verify = value.find((item) => item.kind === "verify")!;
  if (value.some((item) => (item.depends_on ?? []).includes(verify.id))) return false;
  const upstream = ancestors(value, verify);
  if (!value.every((item) => item.id === verify.id || upstream.has(item.id))) return false;
  if (mode !== "max") return true;
  // Every Max Worker waits for every checked Contract Freeze.
  const checked = freezes.map((item) => item.id);
  return value.every(
    (item) => item.kind !== "work_slice" || checked.every((id) => ancestors(value, item).has(id)),
  );
}

function sequential(value: PlanStep[]): boolean {
  if (!labelled(value, ["todo", "verify"]) || value.length < 2) return false;
  const verify = value[value.length - 1];
  const todos = value.slice(0, -1);
  if (verify.kind !== "verify" || verify.id === "builder") return false;
  if (todos.length < 1 || todos.length > 32) return false;
  if (todos.some((item) => item.id === "builder" || (item.depends_on ?? []).length > 0)) return false;
  // The projected Builder edge replaces whatever the Leader named: no edge, the
  // reserved builder id, or the last checklist item the Verify follows.
  const last = todos[todos.length - 1].id;
  const deps = verify.depends_on ?? [];
  return deps.length === 0 || (deps.length === 1 && (deps[0] === last || deps[0] === "builder"));
}

function omittedReasons(
  value: unknown,
  dagPresent: boolean,
  maxPresent: boolean,
): boolean {
  if (value !== undefined && value !== null) {
    if (!record(value)) return false;
    for (const [key, reason] of Object.entries(value)) {
      if ((key !== "dag" && key !== "max") || !nonblank(reason, 512)) return false;
      if (key === "dag" && dagPresent) return false;
      if (key === "max" && maxPresent) return false;
    }
  }
  const map = record(value) ? value : undefined;
  if (!dagPresent && !nonblank(map?.dag, 512)) return false;
  if (!maxPresent && !nonblank(map?.max, 512)) return false;
  return true;
}

export function availableModes(submission: OrchestrationSubmission): Mode[] {
  const out: Mode[] = ["seq"];
  if (submission.modes.dag) out.push("dag");
  if (submission.modes.max) out.push("max");
  return out;
}

export function omittedModeEntries(
  submission: OrchestrationSubmission,
): { mode: "dag" | "max"; reason: string }[] {
  const out: { mode: "dag" | "max"; reason: string }[] = [];
  if (!submission.modes.dag && submission.modes.omitted_reasons?.dag) {
    out.push({ mode: "dag", reason: submission.modes.omitted_reasons.dag });
  }
  if (!submission.modes.max && submission.modes.omitted_reasons?.max) {
    out.push({ mode: "max", reason: submission.modes.omitted_reasons.max });
  }
  return out;
}

export function isSubmission(x: unknown): x is OrchestrationSubmission {
  if (
    !record(x) ||
    !uuid(x.submission_id) ||
    !u32(x.revision) ||
    x.revision === 0 ||
    !uuid(x.source_turn_id) ||
    !record(x.modes)
  )
    return false;
  if (x.approved_mode !== undefined && x.approved_mode !== null && !isMode(x.approved_mode))
    return false;
  if (!optional(x.max_blocker) && !nonblank(x.max_blocker, 128)) return false;
  const m = x.modes;
  const dagPresent = m.dag !== undefined && m.dag !== null;
  const maxPresent = m.max !== undefined && m.max !== null;
  return (
    record(m.seq) &&
    agentConfiguration(m.seq.builder) &&
    sequential(m.seq.steps as PlanStep[]) &&
    (!dagPresent || (record(m.dag) && workflow("dag", m.dag.steps as PlanStep[]))) &&
    (!maxPresent || (record(m.max) && workflow("max", m.max.steps as PlanStep[]))) &&
    omittedReasons(m.omitted_reasons, dagPresent, maxPresent)
  );
}

export function sameSubmission(
  a: OrchestrationSubmission | null,
  b: OrchestrationSubmission | null,
) {
  return a === b || (!!a && !!b && JSON.stringify(a) === JSON.stringify(b));
}

function role(kind: PlanNodeKind, todos: number) {
  switch (kind) {
    case "builder":
      return todos + (todos === 1 ? " step · 1 session" : " steps · 1 session");
    case "work_slice":
      return "Worker";
    case "contract_freeze":
      return "Leader";
    default:
      return "Verify";
  }
}

function planStep(item: PlanStep): PlanNode {
  return {
    id: item.id,
    kind: item.kind as PlanNodeKind,
    title: item.title,
    role: role(item.kind as PlanNodeKind, 0),
    agent: item.agent!,
    depends_on: [...(item.depends_on ?? [])],
    todos: [],
    project_id: item.project_id ?? undefined,
    summary: item.summary ?? undefined,
  };
}

/** The nodes the Client draws for one mode. Sequential shows Builder then Verify. */
export function planNodes(submission: OrchestrationSubmission, mode: Mode): PlanNode[] {
  if (mode === "seq") {
    const todos = submission.modes.seq.steps.filter((item) => item.kind === "todo");
    const verify = submission.modes.seq.steps.find((item) => item.kind === "verify")!;
    return [
      {
        id: "builder",
        kind: "builder",
        title: "Builder",
        role: role("builder", todos.length),
        agent: submission.modes.seq.builder,
        depends_on: [],
        todos: todos.map((item) => item.title),
      },
      // One Builder session, then Verify: the wire may name no edge at all.
      { ...planStep(verify), depends_on: ["builder"] },
    ];
  }
  const plan = submission.modes[mode];
  if (!plan) return [];
  return plan.steps
    .filter((item) => item.kind !== "todo")
    .map((item) => planStep(item));
}

/** What the node names for the model the Host resolved for that agent. */
export function agentLabel(agent: AgentConfiguration) {
  return agent.model === null ? "Runtime default model" : agent.model;
}
