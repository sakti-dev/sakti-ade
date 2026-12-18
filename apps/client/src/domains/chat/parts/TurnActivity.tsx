import { computed, Text, View } from "nsh";
import { ActivityDisclosure } from "./ActivityDisclosure";
import { ActivityIcon } from "./ActivityIcon";
import { ExploreRunRow } from "./ExploreRunRow";
import { ChatMarkdown } from "../components/ChatMarkdown";
import type { ChatActivity, ChatToolActivity } from "../model";
import type { ExploreRun } from "~/contracts/chat";

const labels: Record<ChatToolActivity["kind"], string> = {
  read: "Read file",
  edit: "Edit file",
  write: "Write file",
  search: "Search files",
  command: "Run command",
  other: "Tool call",
};
const namedToolIcons: ReadonlyMap<string, ChatToolActivity["kind"]> = new Map([
  ["explore", "search"],
  ["list_missions", "search"],
  ["get_mission", "read"],
  ["get_verify_findings", "read"],
  ["read_review_file", "read"],
  ["run_tests", "command"],
]);

function title(activity: ChatActivity, running: boolean) {
  if (running) return "Working…";
  if (activity.ended_ms === null) return "Work interrupted";
  const seconds = Math.floor((activity.ended_ms - activity.started_ms) / 1000);
  if (seconds === 0) return "Worked for <1s";
  const hours = Math.floor(seconds / 3600);
  const minutes = Math.floor(seconds / 60) % 60;
  return (
    "Worked for " +
    [hours && hours + "h", minutes && minutes + "m", seconds % 60 && (seconds % 60) + "s"]
      .filter(Boolean)
      .join(" ")
  );
}

function completionTime(ended: number | null) {
  if (!ended) return undefined;
  const date = new Date(ended);
  if (Number.isNaN(date.getTime())) return undefined;
  const hours = date.getHours();
  const minutes = String(date.getMinutes()).padStart(2, "0");
  return `${hours % 12 || 12}:${minutes} ${hours < 12 ? "AM" : "PM"}`;
}

export function TurnActivity(props: {
  activity: ChatActivity;
  running: boolean;
  onOpenExplore?: (run: ExploreRun) => void;
}) {
  const runs = computed(() =>
    props.onOpenExplore ? props.activity.calls.flatMap((call) => call.explore_run ?? []) : [],
  );
  const completed = computed(() => runs().filter((run) => run.status === "completed").length);
  const active = computed(() => runs().filter((run) => run.status === "running").length);
  return (
    <ActivityDisclosure
      label={title(props.activity, props.running)}
      summary={{ timestamp: props.running ? undefined : completionTime(props.activity.ended_ms) }}
    >
      <If when={props.activity.thinking}>
        {(thinking) => (
          <ActivityDisclosure label="Thinking" icon={<ActivityIcon name="thinking" />}>
            <ChatMarkdown markdown={thinking()} streaming={false} />
          </ActivityDisclosure>
        )}
      </If>
      <Each
        of={props.activity.calls.filter((call) => !props.onOpenExplore || !call.explore_run)}
        key={(tool) => tool.ordinal}
      >
        {(tool) => {
          const failure = () => {
            const status = tool().status;
            return status === "failed" || status === "interrupted" ? status : undefined;
          };
          return (
            <ActivityDisclosure
              label={
                (tool().name ?? labels[tool().kind]) + (tool().path ? " · " + tool().path : "")
              }
              failure={failure()}
              icon={
                <ActivityIcon
                  name={namedToolIcons.get(tool().name ?? "") ?? tool().kind}
                  failed={!!failure()}
                />
              }
            >
              <View selectable class="min-w-0 rounded-md bg-dock p-2">
                <Text class="font-mono text-xs text-foreground">
                  {JSON.stringify(
                    {
                      tool: tool().name ?? tool().kind,
                      ...(tool().path ? { path: tool().path } : {}),
                      status: tool().status,
                    },
                    null,
                    2,
                  )}
                </Text>
              </View>
            </ActivityDisclosure>
          );
        }}
      </Each>
      <If when={runs().length > 0}>
        <ActivityDisclosure
          label={runs().length === 1 ? "1 subagent" : `${runs().length} subagents`}
          icon={<ActivityIcon name="explore" />}
        >
          <Text class="px-2 text-xs text-muted-foreground">
            {completed()} done{active() > 0 ? ` · ${active()} running` : ""}
            {runs().length > completed() + active()
              ? ` · ${runs().length - completed() - active()} stopped`
              : ""}
          </Text>
          <Each of={runs()} key={(run) => run.id}>
            {(run) => <ExploreRunRow run={run()} onOpen={(item) => props.onOpenExplore?.(item)} />}
          </Each>
        </ActivityDisclosure>
      </If>
      <If when={props.activity.truncated}>
        <Text class="px-2 text-xs text-muted-foreground">Showing the first 64 tool calls.</Text>
      </If>
    </ActivityDisclosure>
  );
}

function FileGroup(props: { paths: string[]; kind: "edit" | "write" }) {
  const title = () =>
    (props.kind === "edit" ? "Edited " : "Wrote ") +
    props.paths.length +
    (props.paths.length === 1 ? " file" : " files");
  return (
    <If when={props.paths.length > 0}>
      <ActivityDisclosure
        label={title()}
        marker={props.kind === "edit" ? "M" : "◇"}
        markerClass={props.kind === "edit" ? "text-warning" : "text-muted-foreground"}
      >
        <Each of={props.paths} key={(path) => path}>
          {(path) => (
            <View selectable class="px-2 py-1">
              <Text class="font-mono text-xs text-foreground">{path()}</Text>
            </View>
          )}
        </Each>
      </ActivityDisclosure>
    </If>
  );
}

export function TurnFileChanges(props: { activity: ChatActivity }) {
  const files = computed(() => {
    const edited = new Set<string>();
    const written = new Set<string>();
    for (const call of props.activity.calls) {
      if (!call.path || call.status !== "completed") continue;
      if (call.kind === "edit") edited.add(call.path);
      if (call.kind === "write") written.add(call.path);
    }
    return { edited: [...edited], written: [...written] };
  });
  return (
    <If when={files().edited.length || files().written.length}>
      <View class="gap-1">
        <FileGroup kind="edit" paths={files().edited} />
        <FileGroup kind="write" paths={files().written} />
      </View>
    </If>
  );
}
