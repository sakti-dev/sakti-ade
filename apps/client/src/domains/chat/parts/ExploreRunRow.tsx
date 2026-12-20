import { Text, View } from "nsh";
import { Button } from "nsh/base";
import type { ExploreRun } from "~/contracts/chat";
import { ActivityIcon } from "./ActivityIcon";

export function subagentLabel(run: ExploreRun) {
  const preset = run.preset ?? "explore";
  if (preset === "general") return "Subagent";
  return preset.charAt(0).toUpperCase() + preset.slice(1);
}

function duration(run: ExploreRun) {
  if (run.started_ms === undefined || !run.ended_ms) return "";
  const seconds = Math.max(0, Math.floor((run.ended_ms - run.started_ms) / 1000));
  return seconds >= 60 ? `${Math.floor(seconds / 60)}m ${seconds % 60}s` : `${seconds}s`;
}

export function ExploreRunRow(props: { run: ExploreRun; onOpen: (run: ExploreRun) => void }) {
  const failed = () => props.run.status === "failed" || props.run.status === "interrupted";
  const state = () =>
    ({ running: "Running", completed: "Done", failed: "Failed", interrupted: "Interrupted" })[
      props.run.status
    ];
  const preview = () => props.run.reply.trim().split("\n", 1)[0];
  return (
    <Button
      accessibilityLabel={`Open ${subagentLabel(props.run)} run: ${props.run.title}`}
      accessibilityHint={
        failed()
          ? "Run ended before completing. Opens transcript in a tab."
          : "Opens transcript in a tab."
      }
      class="min-w-0 flex-row items-center gap-2 rounded-md border border-border bg-card px-2 py-1.5 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
      onPress={() => props.onOpen(props.run)}
    >
      <ActivityIcon name="subagent" failed={failed()} />
      <View class="min-w-0 flex-1">
        <Text
          class={
            failed() ? "truncate text-xs text-destructive" : "truncate text-xs text-foreground"
          }
        >
          {props.run.title}
        </Text>
        <If when={preview()}>
          <Text class="truncate text-[11px] text-muted-foreground">{preview()}</Text>
        </If>
      </View>
      <Text class="shrink-0 text-[11px] text-muted-foreground">
        {[state(), duration(props.run)].filter(Boolean).join(" · ")}
      </Text>
      <Text accessible={false} class="shrink-0 text-sm text-muted-foreground">
        ↗
      </Text>
    </Button>
  );
}
