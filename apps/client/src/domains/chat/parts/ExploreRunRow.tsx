import { Text, View } from "nsh";
import { Button } from "nsh/base";
import type { ExploreRun } from "~/contracts/chat";
import { ActivityIcon } from "./ActivityIcon";

export function ExploreRunRow(props: { run: ExploreRun; onOpen: (run: ExploreRun) => void }) {
  const failed = () => props.run.status === "failed" || props.run.status === "interrupted";
  return (
    <Button
      accessibilityLabel={"Open Explore run: " + props.run.title}
      accessibilityHint={
        failed()
          ? "Run ended before completing. Opens transcript in a tab."
          : "Opens transcript in a tab."
      }
      class="min-w-0 flex-row items-center gap-2 rounded-md border border-border bg-card px-2 py-1.5 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
      onPress={() => props.onOpen(props.run)}
    >
      <ActivityIcon name="explore" failed={failed()} />
      <View class="min-w-0 flex-1">
        <Text
          class={
            failed() ? "truncate text-xs text-destructive" : "truncate text-xs text-foreground"
          }
        >
          {props.run.title}
        </Text>
        <Text class="text-[11px] text-muted-foreground">
          {props.run.status === "running" ? "Explore subagent · Running" : "Explore subagent"}
        </Text>
      </View>
      <Text accessible={false} class="shrink-0 text-sm text-muted-foreground">
        ↗
      </Text>
    </Button>
  );
}
