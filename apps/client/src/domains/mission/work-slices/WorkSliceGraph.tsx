import { Canvas, colorScheme, computed, Scroll, signal, Text, View, windowSize } from "nsh";
import { Button, HoverCard } from "nsh/base";
import theme from "~/theme.json";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import { graphLayers, sliceStatus, type WorkSlice } from "./work-slices";

const rowHeight = 47;
const rowGap = 8;
const columnGap = 24;
const minWidth = 145;
const cellButton =
  "h-full w-full flex-row items-center gap-2 rounded-[7px] border px-2 hover:border-primary focus-visible:ring-2 focus-visible:ring-ring";

const todoStatus = {
  pending: "Pending",
  in_progress: "In progress",
  done: "Done",
  skipped: "Skipped",
};

export function WorkSliceGraph(props: {
  slices: readonly WorkSlice[];
  state: string | undefined;
  notice: string;
  projectName(id: string): string;
  openSlice(slice: WorkSlice): void;
}) {
  const expanded = signal(true);
  const width = signal(0);
  const layout = computed(() => {
    const layers = graphLayers(props.slices);
    const widest = Math.max(...layers.map((layer) => layer.length), 1);
    const columns = layers.length;
    const cellWidth =
      columns === 0
        ? minWidth
        : Math.max(minWidth, (width() - (columns - 1) * columnGap) / columns);
    const height = widest * (rowHeight + rowGap) - rowGap;
    const nodes = layers.flatMap((layer, column) =>
      layer.map((slice, row) => ({
        slice,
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
      byId: new Map(nodes.map((node) => [node.slice.id, node])),
    };
  });

  return (
    <View
      testID="work-slice-graph"
      class="w-full max-w-[890px] gap-2 self-center py-2"
      onLayout={({ bounds }) => width.set(bounds.size.width)}
    >
      <Button
        expanded={expanded()}
        class="min-h-7 flex-row items-center gap-2 rounded-md px-1 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
        onPress={() => expanded.set(!expanded())}
      >
        <Text class="text-sm font-semibold text-foreground">Orchestration</Text>
        <If when={props.slices.length > 0}>
          <Text class="flex-1 text-xs text-muted-foreground">{props.slices.length} slices</Text>
        </If>
        <DisclosureChevron expanded={expanded()} />
      </Button>
      <If when={expanded()}>
        <If when={props.notice}>
          <Text class="text-xs text-muted-foreground">{props.notice}</Text>
        </If>
        <If
          when={props.slices.length > 0}
          else={
            <Text class="text-xs text-muted-foreground">
              {props.state === "failed" || props.state === "interrupted"
                ? "The Work Slice graph could not be prepared."
                : "Waiting for Work Slices…"}
            </Text>
          }
        >
          <Scroll horizontal class="min-w-0" style={{ height: layout().height }}>
            <View class="relative" style={{ width: layout().width, height: layout().height }}>
              <Canvas
                accessible={false}
                class="pointer-events-none absolute inset-0"
                draw={(cx) => {
                  const graph = layout();
                  cx.strokeStyle = theme.cssVars[colorScheme()].input;
                  cx.lineWidth = 1.4;
                  cx.beginPath();
                  for (const node of graph.nodes) {
                    for (const parentId of node.slice.depends_on) {
                      const parent = graph.byId.get(parentId);
                      if (!parent) continue;
                      const left = parent.x + graph.cellWidth;
                      const right = node.x;
                      const top = parent.y + rowHeight / 2;
                      const bottom = node.y + rowHeight / 2;
                      const turn = left + columnGap / 2;
                      cx.moveTo(left, top);
                      cx.bezierCurveTo(turn, top, right - columnGap / 2, bottom, right, bottom);
                    }
                  }
                  cx.stroke();
                }}
              />
              <Each of={layout().nodes} key={(node) => node.slice.id}>
                {(node) => {
                  const trigger = () => <Button
                    accessibilityLabel={"Open Worker: " + node().slice.title}
                    accessibilityDescription={
                      node().slice.depends_on.length
                        ? "Depends on " +
                          node()
                            .slice.depends_on.map((id) => layout().byId.get(id)?.slice.title ?? id)
                            .join(", ")
                        : undefined
                    }
                    class={
                      cellButton +
                      (node().slice.attempt
                        ? " border-input bg-card"
                        : " border-workspace-outline bg-background")
                    }
                    onPress={() => props.openSlice(node().slice)}
                  >
                    <Text accessible={false} class="text-xs text-primary">
                      {node().slice.attempt ? "◇" : "○"}
                    </Text>
                    <View class="min-w-0 flex-1">
                      <Text class="truncate text-xs font-medium text-foreground">
                        {node().slice.title}
                      </Text>
                      <Text class="truncate text-[10px] text-muted-foreground">
                        {props.projectName(node().slice.project_id) +
                          " · " +
                          sliceStatus(node().slice)}
                      </Text>
                    </View>
                  </Button>;
                  return <View
                    class="absolute"
                    style={{ left: node().x, top: node().y, width: layout().cellWidth, height: rowHeight }}
                  >
                    <If when={node().slice.todos?.length} else={trigger}>
                      <HoverCard
                        placement="bottom"
                        offset={6}
                        margin={8}
                        openDelay={150}
                        closeDelay={200}
                        popupClass="rounded-(--radius) border border-border bg-popover"
                        popupStyle={{ width: Math.max(0, Math.min(280, windowSize().width - 16)) }}
                        trigger={trigger()}
                      >
                        <Scroll class="max-h-[300px]">
                          <View class="gap-2 px-3 py-2.5">
                            <Text class="text-sm font-semibold">{node().slice.title}</Text>
                            <Each of={node().slice.todos ?? []} key={(todo) => todo.id}>
                              {(todo) => <View class="gap-0.5">
                                <Text class="text-xs text-foreground">{todo().text}</Text>
                                <Text class="text-xs text-muted-foreground">
                                  {todoStatus[todo().status] + (todo().reason ? " · " + todo().reason : "")}
                                </Text>
                              </View>}
                            </Each>
                          </View>
                        </Scroll>
                      </HoverCard>
                    </If>
                  </View>;
                }}
              </Each>
            </View>
          </Scroll>
        </If>
      </If>
    </View>
  );
}
