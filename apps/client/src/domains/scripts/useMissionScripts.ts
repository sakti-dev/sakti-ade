import { cleanup, computed, effect, signal, untracked } from "nsh";
import { hostOrigin } from "~/shared/host/host-connection";
import { record } from "~/domains/mission/wire";

export interface Script {
  id: string;
  name: string;
  command: string;
}
export interface ScriptSplit {
  name: string;
  script_ids: string[];
}
export interface ScriptProject {
  id: string;
  name: string;
  directory: string | null;
  notice: string | null;
  scripts: Script[];
  splits: ScriptSplit[];
}
interface Run {
  run_id: string;
  script_id: string;
  name: string;
  command: string;
  state: "running" | "finished" | "failed" | "stopped" | "cleanup_failed";
  exit_code: number | null;
  output?: string;
}
interface Inventory {
  projects: ScriptProject[];
  runs: Run[];
}
interface Manual {
  id: string;
  name: string;
  scope: string;
  project?: ScriptProject;
}
type Managed =
  | { kind: "script"; id: string }
  | { kind: "split"; projectId: string; split: ScriptSplit };
type Selection = Managed | { kind: "manual"; id: string };
type Control = "run" | "restart" | "stop";

function inventory(value: unknown): value is Inventory {
  const text = (x: unknown) => typeof x === "string";
  const optional = (x: unknown) => x === null || text(x);
  return (
    record(value) &&
    Array.isArray(value.projects) &&
    Array.isArray(value.runs) &&
    value.projects.every(
      (p: unknown) =>
        record(p) &&
        text(p.id) &&
        text(p.name) &&
        optional(p.directory) &&
        optional(p.notice) &&
        Array.isArray(p.scripts) &&
        p.scripts.every(
          (s: unknown) => record(s) && text(s.id) && text(s.name) && text(s.command),
        ) &&
        Array.isArray(p.splits) &&
        p.splits.every(
          (s: unknown) =>
            record(s) &&
            text(s.name) &&
            Array.isArray(s.script_ids) &&
            s.script_ids.length === 2 &&
            s.script_ids.every(text),
        ),
    ) &&
    value.runs.every(
      (r: unknown) =>
        record(r) &&
        text(r.run_id) &&
        text(r.script_id) &&
        text(r.name) &&
        text(r.command) &&
        ["running", "finished", "failed", "stopped", "cleanup_failed"].includes(String(r.state)) &&
        (r.exit_code === null || Number.isInteger(r.exit_code)) &&
        (r.output === undefined || text(r.output)),
    )
  );
}

const empty: Inventory = { projects: [], runs: [] };

export function useMissionScripts(
  mission: () => string,
  visible: () => boolean,
  openTerminal: () => void,
  preferredProject: () => string | null,
  checkout: () => string | null,
) {
  const scope = () =>
    mission() ? "/v1/missions/" + mission() : checkout() ? "/v1/projects/" + checkout() : "";
  const data = signal<{ scope: string; data: Inventory } | null>(null);
  const error = signal<string | null>(null);
  const selection = signal<Record<string, Selection | undefined>>({});
  const pending = signal<string[]>([]);
  const manual = signal<Manual[]>([]);
  let serial = 0;
  let poll: AbortController | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let revision = 0;

  const current = (): Inventory => {
    const value = data();
    return value?.scope === scope() ? value.data : empty;
  };
  const selected = () => selection()[scope()];
  const setSelected = (item?: Selection) => selection.set({ ...selection(), [scope()]: item });
  const manuals = computed(() => manual().filter((entry) => entry.scope === scope()));
  const projectForScript = (id: string) =>
    current().projects.find((p) => id.startsWith(p.id + ":"));
  const findRun = (id: string) => current().runs.find((run) => run.script_id === id);
  const currentProject = () => {
    const active = selected();
    return active?.kind === "script"
      ? projectForScript(active.id)
      : active?.kind === "split"
        ? current().projects.find((p) => p.id === active.projectId)
        : manuals().find((entry) => entry.id === active?.id)?.project;
  };

  function stopPolling() {
    poll?.abort();
    clearTimeout(timer);
  }
  async function refresh(id: string, controller: AbortController) {
    const generation = ++revision;
    const accept = () => scope() === id && !controller.signal.aborted && generation === revision;
    try {
      const response = await fetch(hostOrigin + id + "/scripts", {
        cache: "no-store",
        signal: AbortSignal.any([controller.signal, AbortSignal.timeout(8000)]),
      });
      if (!response.ok) throw new Error();
      const body: unknown = await response.json();
      if (!inventory(body)) throw new Error();
      if (accept()) {
        data.set({ scope: id, data: body });
        error.set(null);
      }
    } catch {
      if (accept()) error.set("Could not load scripts for this checkout.");
    }
  }
  effect(() => {
    const id = scope();
    const shown = visible();
    stopPolling();
    untracked(() => error.set(null));
    if (!shown || !id) return;
    const controller = new AbortController();
    poll = controller;
    async function tick() {
      await refresh(id, controller);
      if (!controller.signal.aborted) timer = setTimeout(() => void tick(), 2000);
    }
    void tick();
  });
  cleanup(stopPolling);

  async function control(id: string, action: Control) {
    const target = scope();
    const key = target + ":" + id;
    if (!target || pending().includes(key)) return;
    pending.set([...pending(), key]);
    let message: string | null = null;
    try {
      const response = await fetch(hostOrigin + target + "/scripts", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ action, script_id: id }),
        signal: AbortSignal.timeout(12000),
      });
      if (!response.ok) {
        const issue: unknown = await response.json();
        message =
          record(issue) && issue.error === "cleanup"
            ? "The previous process hasn’t exited. It can’t be restarted yet."
            : "Could not " + action + " this script.";
      }
    } catch {
      message = "Could not " + action + " this script.";
    } finally {
      pending.set(pending().filter((request) => request !== key));
      if (scope() === target && poll && !poll.signal.aborted) {
        await refresh(target, poll);
        if (message && scope() === target) error.set(message);
      }
    }
  }

  function standaloneScripts(project: ScriptProject) {
    const grouped = new Set(project.splits.flatMap((split) => split.script_ids));
    const entries = new Map(
      project.scripts.map((script) => [script.id, { ...script, available: true }]),
    );
    for (const run of current().runs) {
      if (run.script_id.startsWith(project.id + ":") && !entries.has(run.script_id)) {
        entries.set(run.script_id, {
          id: run.script_id,
          name: run.name,
          command: run.command,
          available: false,
        });
      }
    }
    return [...entries.values()].filter((script) => !grouped.has(script.id));
  }

  function selectScript(id: string) {
    setSelected({ kind: "script", id });
    openTerminal();
  }

  function selectSplit(projectId: string, split: ScriptSplit) {
    setSelected({ kind: "split", projectId, split });
    openTerminal();
  }

  const manualProject = () => {
    const active = currentProject();
    if (active?.directory) return active;
    const projects = current().projects;
    return (
      projects.find((p) => p.id === preferredProject() && p.directory) ??
      projects.find((p) => p.directory)
    );
  };

  function newTerminal() {
    const project = manualProject();
    if (scope() && !project) return;
    const index = ++serial;
    const entry = {
      id: "terminal:" + index,
      name: index === 1 ? "Local shell" : "Shell " + index,
      scope: scope(),
      project,
    };
    manual.set([...manual(), entry]);
    setSelected({ kind: "manual", id: entry.id });
    openTerminal();
  }
  function selectTerminal(id: string) {
    setSelected({ kind: "manual", id });
  }
  function closeTerminal(id: string) {
    manual.set(manual().filter((entry) => entry.id !== id));
    const item = selected();
    if (item?.kind !== "manual" || item.id !== id) return;
    const next = manuals().at(-1);
    if (next) selectTerminal(next.id);
    else setSelected();
  }
  return {
    scope,
    current,
    error,
    selected,
    control,
    findRun,
    standaloneScripts,
    manuals,
    allManuals: manual,
    busy: (id: string) => pending().includes(scope() + ":" + id),
    selectScript,
    selectSplit,
    selectTerminal,
    newTerminal,
    closeTerminal,
    canOpenTerminal: () => !scope() || !!manualProject(),
  };
}
