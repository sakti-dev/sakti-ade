import type {
  MissionOrchestrationSnapshotDto,
  OrchestratorEdgeDto,
  OrchestratorNodeDto,
  TaskTodoItemDto,
  TaskTodoStatus,
} from "@sakti-code/server";
import {
  FiAlertTriangle,
  FiCheck,
  FiChevronDown,
  FiChevronRight,
  FiCpu,
  FiGitCommit,
  FiShield,
  FiTerminal,
} from "solid-icons/fi";
import { createEffect, createMemo, createSignal, For, Show } from "solid-js";

import { openAgentTab } from "~/domains/tabs/stores/tabs-store";
import { resumeMission } from "~/domains/chat/stores/chat-store";
import { cn } from "~/shared/lib/cn";

import { activeWorkspace, orchestrationForMission } from "../stores/workspace-store";

interface Point {
  readonly x: number;
  readonly y: number;
}

const SVG_WIDTH = 640;
/** Used until the panel has been measured (and in non-layouting test environments). */
const SVG_FALLBACK_HEIGHT = 225;
const TIER_Y: Record<OrchestratorNodeDto["role"], number> = {
  leader: 34,
  verify: 198,
  wire: 152,
  worker: 116,
};

const computeNodePositions = (nodes: readonly OrchestratorNodeDto[]): Record<string, Point> => {
  const byRole = new Map<OrchestratorNodeDto["role"], OrchestratorNodeDto[]>();
  for (const node of nodes) {
    const list = byRole.get(node.role) ?? [];
    list.push(node);
    byRole.set(node.role, list);
  }
  const hasWire = (byRole.get("wire")?.length ?? 0) > 0;
  const result: Record<string, Point> = {};
  for (const [role, list] of byRole.entries()) {
    const count = list.length;
    const y = role === "verify" && !hasWire ? 190 : TIER_Y[role];
    for (const [index, node] of list.entries()) {
      const x = ((index + 1) / (count + 1)) * SVG_WIDTH;
      result[node.id] = { x, y };
    }
  }
  return result;
};

const bezierPath = (from: Point, to: Point): string => {
  const dy = Math.max(24, (to.y - from.y) * 0.55);
  return `M ${from.x} ${from.y} C ${from.x} ${from.y + dy}, ${to.x} ${to.y - dy}, ${to.x} ${to.y}`;
};

const EDGE_STYLE_BY_STATE: Record<
  OrchestratorEdgeDto["state"],
  { readonly stroke: string; readonly pulse: string | null }
> = {
  active: { pulse: "stroke-primary", stroke: "stroke-primary/45" },
  "active-amber": { pulse: "stroke-warning", stroke: "stroke-warning/50" },
  done: { pulse: null, stroke: "stroke-success/55" },
  steering: { pulse: "stroke-violet-400", stroke: "stroke-violet-500/55" },
  waiting: { pulse: null, stroke: "stroke-border" },
};

const isAlertNode = (node: OrchestratorNodeDto): boolean =>
  node.status !== "interrupted" &&
  (node.lastAlert !== undefined ||
    node.health === "struggling" ||
    node.health === "asking");

const attemptLabel = (node: OrchestratorNodeDto): string | null =>
  node.attemptNumber !== undefined && node.attemptNumber > 1 ? `#${node.attemptNumber}` : null;

interface MeasuredGeometry {
  readonly height: number;
  readonly points: Readonly<Record<string, Point>>;
}

interface TodoProgress {
  readonly completed: number;
  readonly list: readonly TaskTodoItemDto[];
  readonly total: number;
}

const TODO_STATUS_STYLE: Record<TaskTodoStatus, { readonly dot: string; readonly text: string }> = {
  completed: { dot: "border-success/60 bg-success/20 text-success", text: "text-muted-foreground" },
  in_progress: { dot: "border-primary bg-primary/30", text: "text-foreground" },
  pending: { dot: "border-border", text: "text-muted-foreground" },
};

/** Ordered **Todos** of a Work Slice, or `null` when it has none (no UI at all). */
const todoProgress = (node: OrchestratorNodeDto): TodoProgress | null => {
  const list = node.todos ?? [];
  if (list.length === 0) {
    return null;
  }
  return {
    completed: list.filter((todo) => todo.status === "completed").length,
    list,
    total: list.length,
  };
};

const statusBadge = (
  node: OrchestratorNodeDto,
): { readonly label: string; readonly className: string } => {
  if (isAlertNode(node)) {
    return {
      className: "border-warning/50 bg-warning/15 text-warning",
      label: node.lastAlert ?? "Needs Leader",
    };
  }
  switch (node.status) {
    case "active": {
      return {
        className: "border-primary/40 bg-primary/15 text-primary",
        label: "Active",
      };
    }
    case "done": {
      return {
        className: "border-success/40 bg-success/15 text-success",
        label: "Done",
      };
    }
    case "parked": {
      return {
        className: "border-warning/40 bg-warning/15 text-warning",
        label: "Parked",
      };
    }
    case "interrupted": {
      return {
        className: "border-warning/50 bg-warning/15 text-warning",
        label: "Interrupted",
      };
    }
    case "failed": {
      return {
        className: "border-destructive/40 bg-destructive/15 text-destructive",
        label: "Failed",
      };
    }
    case "waiting": {
      return {
        className: "border-border bg-secondary text-muted-foreground",
        label: "Waiting",
      };
    }
  }
};

const NodeIcon = (props: { readonly role: OrchestratorNodeDto["role"] }) => {
  switch (props.role) {
    case "leader": {
      return <FiCpu aria-hidden="true" size={12} />;
    }
    case "worker": {
      return <FiTerminal aria-hidden="true" size={12} />;
    }
    case "wire": {
      return <FiGitCommit aria-hidden="true" size={12} />;
    }
    case "verify": {
      return <FiShield aria-hidden="true" size={12} />;
    }
  }
};

const DagNodeButton = (props: {
  readonly node: OrchestratorNodeDto;
  readonly missionId: string;
}) => {
  const badge = () => statusBadge(props.node);
  const isAlert = () => isAlertNode(props.node);
  const attempt = () => attemptLabel(props.node);
  const todos = createMemo(() => todoProgress(props.node));

  return (
    <button
      class={cn(
        "bg-card hover:bg-accent/70 flex max-w-[230px] min-w-[172px] cursor-pointer flex-col gap-1 rounded-md border px-2.5 py-1.5 text-left transition-colors",
        isAlert()
          ? "border-warning/50"
          : props.node.status === "active"
            ? "border-primary/50"
            : "border-border",
      )}
      data-dag-node={props.node.id}
      data-testid={`dag-node-${props.node.id}`}
      onClick={() =>
        openAgentTab({
          id: props.node.id,
          missionStep: props.node.missionStep,
          title: props.node.title,
          workspaceId: props.node.workerWorkspaceId ?? props.missionId,
        })
      }
      type="button"
    >
      <div class="flex items-center justify-between gap-2">
        <span class="text-foreground inline-flex min-w-0 items-center gap-1.5 text-[11.5px] font-semibold">
          <span
            class={cn(
              "inline-flex shrink-0",
              props.node.status === "active"
                ? "text-primary"
                : props.node.status === "done"
                  ? "text-success"
                  : "text-muted-foreground",
            )}
          >
            <NodeIcon role={props.node.role} />
          </span>
          <span class="truncate">{props.node.title}</span>
          <Show when={attempt()}>
            {(label) => (
              <span
                class="border-border bg-secondary text-muted-foreground shrink-0 rounded border px-1 py-0.5 font-mono text-[9.5px] leading-none font-medium"
                data-testid={`dag-node-attempt-${props.node.id}`}
              >
                {label()}
              </span>
            )}
          </Show>
        </span>
        <span
          class={cn(
            "inline-flex shrink-0 items-center gap-1 rounded border px-1.5 py-0.5 text-[10px] leading-none font-medium",
            badge().className,
          )}
          data-testid={`dag-node-status-${props.node.id}`}
        >
          <Show when={isAlert()}>
            <FiAlertTriangle aria-hidden="true" size={9} />
          </Show>
          {badge().label}
        </span>
      </div>
      <span class="text-muted-foreground truncate text-[10.5px]">{props.node.subtitle}</span>
      <Show when={todos()}>
        {(progress) => (
          <div
            class="border-border/70 mt-0.5 flex flex-col gap-[3px] border-t pt-1.5"
            data-testid={`dag-node-todos-${props.node.id}`}
          >
            <span
              class={cn(
                "font-mono text-[9.5px] leading-none font-medium",
                progress().completed === progress().total ? "text-success" : "text-muted-foreground",
              )}
              data-testid={`dag-node-todos-progress-${props.node.id}`}
            >
              {`${progress().completed}/${progress().total} todos`}
            </span>
            <For each={progress().list}>
              {(todo, index) => (
                <div
                  class="flex items-start gap-1.5"
                  data-status={todo.status}
                  data-testid={`dag-node-todo-${props.node.id}-${index()}`}
                >
                  <span
                    aria-hidden="true"
                    class={cn(
                      "mt-[2px] inline-flex size-[9px] shrink-0 items-center justify-center rounded-full border",
                      TODO_STATUS_STYLE[todo.status].dot,
                    )}
                  >
                    <Show when={todo.status === "completed"}>
                      <FiCheck size={7} />
                    </Show>
                  </span>
                  <span
                    class={cn(
                      "min-w-0 truncate text-[10px] leading-[12px]",
                      TODO_STATUS_STYLE[todo.status].text,
                    )}
                    title={todo.content}
                  >
                    {todo.content}
                  </span>
                </div>
              )}
            </For>
          </div>
        )}
      </Show>
    </button>
  );
};

/**
 * Live Orchestrator DAG rendered as the last item of the Mission chat during
 * `build` and `review`. Displays Specify · Leader on top, worker node(s) below,
 * Verify · Judge at the bottom, and animated SVG bezier wires between them.
 */
export const OrchestratorDag = () => {
  const [collapsed, setCollapsed] = createSignal(false);

  const mission = createMemo(() => {
    const active = activeWorkspace();
    return active.type === "mission" ? active.mission : null;
  });

  const visible = createMemo(() => {
    const current = mission();
    if (current === null) {
      return false;
    }
    return current.phase === "build" || current.phase === "verify";
  });

  const snapshot = createMemo<MissionOrchestrationSnapshotDto | null>(() => {
    const current = mission();
    return current === null ? null : orchestrationForMission(current);
  });

  const leaderNodes = createMemo(() => snapshot()?.nodes.filter((n) => n.role === "leader") ?? []);
  const workerNodes = createMemo(() => snapshot()?.nodes.filter((n) => n.role === "worker") ?? []);
  const wireNodes = createMemo(() => snapshot()?.nodes.filter((n) => n.role === "wire") ?? []);
  const verifyNodes = createMemo(() => snapshot()?.nodes.filter((n) => n.role === "verify") ?? []);
  /** A wedged run: the circuit breaker left at least one task `failed`. */
  const hasFailedNodes = createMemo(
    () => (snapshot()?.nodes ?? []).some((n) => n.status === "failed"),
  );
  const needsResume = createMemo(
    () => snapshot()?.awaitingResume || (snapshot()?.nodes ?? []).some((n) => n.status === "interrupted"),
  );

  let graphRef: HTMLDivElement | undefined;
  const [measured, setMeasured] = createSignal<MeasuredGeometry | null>(null);

  const measure = (): void => {
    const container = graphRef;
    if (container === undefined) {
      return;
    }
    const box = container.getBoundingClientRect();
    if (box.width <= 0 || box.height <= 0) {
      return;
    }
    const points: Record<string, Point> = {};
    for (const element of container.querySelectorAll<HTMLElement>("[data-dag-node]")) {
      const id = element.dataset.dagNode;
      if (id === undefined) {
        continue;
      }
      const rect = element.getBoundingClientRect();
      points[id] = {
        x: ((rect.left + rect.width / 2 - box.left) / box.width) * SVG_WIDTH,
        y: rect.top + rect.height / 2 - box.top,
      };
    }
    setMeasured({ height: box.height, points });
  };

  /**
   * Work Slice **Todos** change node card heights, so wires anchor to measured card
   * centers instead of the static tier rows. Unmeasured nodes fall back to `TIER_Y`,
   * which also keeps SVG coordinates deterministic in non-layouting environments.
   */
  const geometry = createMemo<MeasuredGeometry>(() => {
    const current = snapshot();
    const fallback = current === null ? {} : computeNodePositions(current.nodes);
    const box = measured();
    if (box === null) {
      return { height: SVG_FALLBACK_HEIGHT, points: fallback };
    }
    return { height: box.height, points: { ...fallback, ...box.points } };
  });

  createEffect(
    () => ({ collapsed: collapsed(), graph: snapshot() }),
    () => {
      measure();
      window.addEventListener("resize", measure);
      return () => window.removeEventListener("resize", measure);
    },
  );

  const edgesWithPositions = createMemo(() => {
    const current = snapshot();
    if (!current) {
      return [];
    }
    const { points } = geometry();
    return current.edges
      .map((edge) => {
        const from = points[edge.from];
        const to = points[edge.to];
        if (!from || !to) {
          return null;
        }
        const style = EDGE_STYLE_BY_STATE[edge.state];
        return {
          d: bezierPath(from, to),
          pulseClass: style.pulse,
          state: edge.state,
          strokeClass: style.stroke,
        };
      })
      .filter((entry): entry is NonNullable<typeof entry> => entry !== null);
  });

  return (
    <Show when={visible() && snapshot()}>
      {(graph) => (
        <section
          aria-label="Orchestrator DAG"
          class="w-full py-2"
          data-testid="orchestrator-dag"
        >
          <div class="mx-auto flex w-full max-w-[720px] flex-col gap-2">
            <div class="flex items-center gap-2">
              <button
                aria-expanded={collapsed() ? "false" : "true"}
                class="text-muted-foreground hover:text-foreground inline-flex cursor-pointer items-center gap-1.5 text-[11px] font-medium transition-colors"
                onClick={() => setCollapsed((prev) => !prev)}
                type="button"
              >
                <Show fallback={<FiChevronDown aria-hidden="true" size={12} />} when={collapsed()}>
                  <FiChevronRight aria-hidden="true" size={12} />
                </Show>
                <span>Orchestrator DAG</span>
                <span class="border-border bg-secondary text-muted-foreground rounded border px-1.5 py-0.5 font-mono text-[10px] uppercase">
                  {graph().mode}
                </span>
              </button>
              <Show when={hasFailedNodes()}>
                <button
                  class="border-warning/40 bg-warning/15 text-warning hover:bg-warning/25 inline-flex cursor-pointer items-center rounded border px-1.5 py-0.5 text-[10px] font-medium transition-colors"
                  data-testid="dag-retry-failed"
                  onClick={() => resumeMission(graph().workspaceId)}
                  type="button"
                >
                  Retry failed
                </button>
              </Show>
              <Show when={needsResume()}>
                <button
                  class="border-warning/50 bg-warning/15 text-warning hover:bg-warning/25 inline-flex cursor-pointer items-center rounded border px-1.5 py-0.5 text-[10px] font-medium transition-colors"
                  data-testid="dag-resume-all"
                  onClick={() => resumeMission(graph().workspaceId)}
                  type="button"
                >
                  Resume All
                </button>
              </Show>
            </div>

            <Show when={!collapsed()}>
              <div
                class="relative mx-auto w-full max-w-[640px] py-1"
                ref={(el: HTMLDivElement) => {
                  graphRef = el;
                }}
              >
                <svg
                  aria-hidden="true"
                  class="pointer-events-none absolute inset-0 h-full w-full"
                  preserveAspectRatio="none"
                  viewBox={`0 0 ${SVG_WIDTH} ${geometry().height}`}
                >
                  <For each={edgesWithPositions()}>
                    {(edge) => (
                      <>
                        <path
                          class={cn("fill-none", edge.strokeClass)}
                          d={edge.d}
                          data-state={edge.state}
                          stroke-dasharray={edge.state === "waiting" ? "4 4" : undefined}
                          stroke-width="1.5"
                        />
                        <Show when={edge.pulseClass}>
                          {(pulse) => (
                            <path
                              class={cn("dag-wire-pulse fill-none", pulse())}
                              d={edge.d}
                              stroke-linecap="round"
                              stroke-width="2"
                            />
                          )}
                        </Show>
                      </>
                    )}
                  </For>
                </svg>

                <div class="relative z-10 flex flex-col gap-5">
                  <div class="flex flex-wrap items-center justify-center gap-3">
                    <For each={leaderNodes()}>
                      {(node) => <DagNodeButton missionId={graph().workspaceId} node={node} />}
                    </For>
                  </div>

                  <div class="flex flex-wrap items-center justify-center gap-3">
                    <For each={workerNodes()}>
                      {(node) => <DagNodeButton missionId={graph().workspaceId} node={node} />}
                    </For>
                  </div>

                  <Show when={wireNodes().length > 0}>
                    <div class="flex flex-wrap items-center justify-center gap-3">
                      <For each={wireNodes()}>
                        {(node) => <DagNodeButton missionId={graph().workspaceId} node={node} />}
                      </For>
                    </div>
                  </Show>

                  <div class="flex flex-wrap items-center justify-center gap-3">
                    <For each={verifyNodes()}>
                      {(node) => <DagNodeButton missionId={graph().workspaceId} node={node} />}
                    </For>
                  </div>
                </div>
              </div>
            </Show>
          </div>
        </section>
      )}
    </Show>
  );
};
