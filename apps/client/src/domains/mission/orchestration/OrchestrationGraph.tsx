import { Canvas, colorScheme, computed, Image, Scroll, signal, Text, token, View, windowSize } from "nsh";
import { Button, HoverCard } from "nsh/base";
import { providerDisplayName } from "~/domains/agents/ComposerModelPicker";
import codexLogo from "~/domains/agents/icons/codex.svg";
import piLogo from "~/domains/agents/icons/pi.svg";
import theme from "~/theme.json";
import { graphLayers } from "../work-slices/work-slices";
import { agentLabel, type AgentConfiguration, type PlanNode } from "./wire";

const rowHeight = 62;
const rowGap = 8;
const columnGap = 24;
const minWidth = 152;
const nodeClass =
  "items-stretch justify-center gap-0.5 rounded-(--radius) border px-2 py-1.5 " +
  "motion-safe:transition-colors motion-safe:duration-[120ms] " +
  "hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring";
const logos = new Map([
  ["pi", piLogo],
  ["codex", codexLogo],
]);
const fallbackIcon = "M3 5h18v14H3zM7 9l3 3-3 3m6 0h4";

export function agentText(agent: AgentConfiguration) {
  return providerDisplayName(agent.agent_id) + " · " + agentLabel(agent);
}

export function AgentMark(props: { agent: AgentConfiguration }) {
  const logo = () => logos.get(props.agent.agent_id);
  const tint = () =>
    props.agent.agent_id === "codex" || props.agent.agent_id === "pi"
      ? theme.cssVars[colorScheme()].foreground
      : undefined;
  return (
    <If
      when={logo()}
      else={
        <Image
          accessible={false}
          fadeDuration={0}
          class="size-3 shrink-0"
          src={
            "data:image/svg+xml," +
            encodeURIComponent(
              `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="${token("muted-foreground")}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="${fallbackIcon}"/></svg>`,
            )
          }
        />
      }
    >
      {(src) => (
        <Image
          accessible={false}
          fadeDuration={0}
          src={src()}
          class="size-3 shrink-0 object-contain"
          style={{ tintColor: tint() }}
        />
      )}
    </If>
  );
}

function bounds(node: PlanNode, nodes: readonly PlanNode[], projectName: (id: string) => string) {
  const project = node.project_id ? projectName(node.project_id) : undefined;
  const waits = node.depends_on.map(
    (id) => nodes.find((item) => item.id === id)?.title ?? id,
  );
  return {
    project,
    waits: waits.length ? "Waits for " + waits.join(" and ") + "." : "First step in this plan.",
  };
}

function NodeDetails(props: {
  node: PlanNode;
  nodes: readonly PlanNode[];
  projectName: (id: string) => string;
}) {
  const detail = () => bounds(props.node, props.nodes, props.projectName);
  return (
    <View class="gap-2 px-3 py-2.5">
      <View class="gap-0.5">
        <Text class="text-sm font-semibold text-foreground">{props.node.title}</Text>
        <Text class="text-xs text-muted-foreground">
          {props.node.role + (detail().project ? " · " + detail().project : "")}
        </Text>
      </View>
      <View class="flex-row items-center gap-1.5">
        <AgentMark agent={props.node.agent} />
        <Text class="min-w-0 flex-1 truncate text-xs text-foreground">
          {agentText(props.node.agent)}
        </Text>
      </View>
      <If when={props.node.summary}>
        {(summary) => <Text class="text-xs text-foreground">{summary()}</Text>}
      </If>
      <If when={props.node.kind === "builder"}>
        <Text class="text-xs text-muted-foreground">Runs the checklist in one fresh Build session.</Text>
      </If>
      <If when={props.node.todos.length > 0}>
        <View class="gap-1" accessibilityLabel="Checklist">
          <Each
            of={props.node.todos.map((text, index) => ({ text, index }))}
            key={(item) => String(item.index)}
          >
            {(item) => (
              <Text class="text-xs text-muted-foreground">{item().index + 1 + ". " + item().text}</Text>
            )}
          </Each>
        </View>
      </If>
      <Text class="text-xs text-muted-foreground">{detail().waits}</Text>
    </View>
  );
}

function Node(props: {
  node: PlanNode;
  nodes: readonly PlanNode[];
  width: number;
  projectName: (id: string) => string;
}) {
  return (
    <HoverCard
      placement="bottom"
      offset={6}
      margin={8}
      openDelay={150}
      closeDelay={200}
      popupClass="rounded-(--radius) border border-border bg-popover"
      popupStyle={{ width: Math.max(0, Math.min(280, windowSize().width - 16)) }}
      trigger={
        <Button
          accessibilityLabel={props.node.title}
          accessibilityDescription={
            props.node.role + " · " + agentText(props.node.agent)
          }
          class={nodeClass + (props.node.kind === "verify" ? " border-dashed" : "")}
          style={{ width: props.width, height: rowHeight }}
        >
          <Text class="truncate text-[11px] text-muted-foreground">{props.node.role}</Text>
          <Text class="truncate text-[13px] font-semibold text-foreground">{props.node.title}</Text>
          <View class="min-w-0 flex-row items-center gap-1.5">
            <AgentMark agent={props.node.agent} />
            <Text class="truncate text-[11px] text-primary">{agentText(props.node.agent)}</Text>
          </View>
        </Button>
      }
    >
      <NodeDetails node={props.node} nodes={props.nodes} projectName={props.projectName} />
    </HoverCard>
  );
}

export function OrchestrationGraph(props: {
  nodes: readonly PlanNode[];
  projectName: (id: string) => string;
}) {
  const width = signal(0);
  const layout = computed(() => {
    const layers = graphLayers(props.nodes);
    const widest = Math.max(...layers.map((layer) => layer.length), 1);
    const columns = layers.length;
    const cellWidth =
      columns === 0
        ? minWidth
        : Math.max(minWidth, (width() - (columns - 1) * columnGap) / columns);
    const height = widest * (rowHeight + rowGap) - rowGap;
    const nodes = layers.flatMap((layer, column) =>
      layer.map((node, row) => ({
        node,
        x: column * (cellWidth + columnGap),
        y:
          (height - (layer.length * (rowHeight + rowGap) - rowGap)) / 2 +
          row * (rowHeight + rowGap),
      })),
    );
    return {
      height,
      width: Math.max(columns * (cellWidth + columnGap) - columnGap, 0),
      cellWidth,
      nodes,
      byId: new Map(nodes.map((node) => [node.node.id, node])),
    };
  });

  return (
    <View
      testID="orchestration-graph"
      class="w-full min-w-0"
      onLayout={({ bounds }) => width.set(bounds.size.width)}
    >
      <Scroll horizontal class="min-w-0" style={{ height: layout().height }}>
        <View class="relative" style={{ width: layout().width, height: layout().height }}>
          <Canvas
            accessible={false}
            class="pointer-events-none absolute inset-0"
            draw={(cx) => {
              const plan = layout();
              cx.strokeStyle = theme.cssVars[colorScheme()].input;
              cx.lineWidth = 1.4;
              cx.beginPath();
              for (const node of plan.nodes) {
                for (const parentId of node.node.depends_on) {
                  const parent = plan.byId.get(parentId);
                  if (!parent) continue;
                  const left = parent.x + plan.cellWidth;
                  const right = node.x;
                  const top = parent.y + rowHeight / 2;
                  const bottom = node.y + rowHeight / 2;
                  cx.moveTo(left, top);
                  cx.bezierCurveTo(
                    left + columnGap / 2,
                    top,
                    right - columnGap / 2,
                    bottom,
                    right,
                    bottom,
                  );
                }
              }
              cx.stroke();
            }}
          />
          <Each of={layout().nodes} key={(entry) => entry.node.id}>
            {(entry) => (
              <View class="absolute" style={{ left: entry().x, top: entry().y }}>
                <Node
                  node={entry().node}
                  nodes={props.nodes}
                  width={layout().cellWidth}
                  projectName={props.projectName}
                />
              </View>
            )}
          </Each>
        </View>
      </Scroll>
    </View>
  );
}
