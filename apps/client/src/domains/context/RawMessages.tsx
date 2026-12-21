import { cleanup, effect, Scroll, signal, Text, untracked, View } from "nsh";
import { Button } from "nsh/base";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import { ActionButton } from "~/shared/ui/plan-controls";
import { type RawEvent, type RawRuntime } from "./context-api";
import { rawReader, type RawState } from "./raw-reader";

const runtimeNames: Record<RawRuntime, string> = { pi: "Pi", codex: "Codex", "mistral-vibe": "Mistral Vibe" };
const kindNames: Record<RawEvent["kind"], string> = {
  prompt: "Prompt", assistant_delta: "Assistant update", tool_call: "Tool call",
  tool_result: "Tool result", permission: "Permission", turn_end: "Turn end",
  runtime_event: "Runtime event", capture_gap: "Capture gap",
};
function direction(event: RawEvent, runtime: RawRuntime | null) {
  const peer = runtime ? runtimeNames[runtime] : "Runtime";
  switch (event.direction) {
    case "host_to_runtime": return "Host → " + peer;
    case "runtime_to_host": return peer + " → Host";
    case "host_to_codemode": return "Host → Code Mode";
    case "codemode_to_host": return "Code Mode → Host";
    case null: return "Capture gap";
  }
}

function RawDisclosure(props: { operation: string; event: RawEvent; runtime: RawRuntime | null }) {
  const open = signal(false);
  const origin = () => direction(props.event, props.runtime);
  const tags = () => [
    props.event.channel === "adapter" ? "Runtime adapter" : "Code Mode",
    kindNames[props.event.kind], props.event.redacted ? "Redacted" : "", props.event.truncated ? "Truncated" : "",
  ].filter(Boolean).join(" · ");
  return (
    <View class="min-w-0 border-b border-workspace-outline">
      <Button
        expanded={open()}
        testID={"raw-event-" + props.operation + "-" + props.event.seq}
        accessibilityLabel={"Event " + props.event.seq + ": " + origin() + ", " + props.event.label + ", " + tags()}
        class="min-h-9 min-w-0 flex-row items-center gap-2 px-2 py-1.5 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
        onPress={() => open.update((value) => !value)}
      >
        <View class="min-w-0 flex-1">
          <Text class="truncate text-sm font-medium text-foreground">{origin() + " · " + props.event.label}</Text>
          <Text class="truncate text-xs text-muted-foreground">
            {"#" + props.event.seq + " · " + tags() + " · " + new Date(props.event.observed_ms).toLocaleString()}
          </Text>
        </View>
        <DisclosureChevron expanded={open()} />
      </Button>
      <If when={open()}>
        <View class="min-w-0 gap-1 bg-background p-2">
          <If when={props.event.script_id !== null}>
            <Text class="font-mono text-xs text-muted-foreground">{"Script: " + props.event.script_id}</Text>
          </If>
          <If when={props.event.call_id !== null}>
            <Text class="font-mono text-xs text-muted-foreground">{"Call: " + props.event.call_id}</Text>
          </If>
          <Scroll
            testID={"raw-payload-" + props.operation + "-" + props.event.seq}
            accessibilityLabel="Recorded JSON payload"
            class="min-w-0 w-full"
            style={{ maxHeight: 300 }}
            contentClass="min-w-0 w-full"
          >
            <View selectable class="min-w-0 w-full rounded-md bg-dock p-2">
              <Text class="min-w-0 font-mono text-xs text-foreground">
                {props.event.payload === null && (props.event.truncated || props.event.kind === "capture_gap")
                  ? "Payload not available."
                  : JSON.stringify(props.event.payload, null, 2)}
              </Text>
            </View>
          </Scroll>
        </View>
      </If>
    </View>
  );
}

export function RawMessages(props: { operation: string; status: string }) {
  const state = signal<RawState>({ page: undefined, busy: true, failed: false });
  const reader = rawReader(props.operation, state.set);
  cleanup(reader.dispose);
  void reader.read();
  // Tail only the active, already caught-up operation. If there are more
  // pages, the person decides when to load them. Never poll a closed row.
  let lastStatus = props.status;
  let finalRead = false;
  effect(() => {
    const status = props.status;
    if (status !== lastStatus) {
      finalRead = lastStatus === "running" && status !== "running";
      lastStatus = status;
    }
    const current = state();
    if (current.busy) return;
    if (finalRead) {
      finalRead = false;
      if (!current.page?.next_after) untracked(() => void reader.read());
      return;
    }
    if (status !== "running" || current.failed || !current.page ||
      current.page.capture_status === "unsupported" || current.page.next_after !== null) return;
    const timer = setTimeout(() => void reader.read(), 2000);
    cleanup(() => clearTimeout(timer));
  });
  const page = () => state().page;
  const hint = () => {
    const value = page();
    if (value === null) return "Raw capture unavailable for this turn or Host version.";
    if (value?.capture_status === "unsupported") return "This runtime does not support raw capture.";
    if (value?.capture_status === "not_recorded") return "No raw messages were recorded for this turn.";
    return "";
  };
  return (
    <View class="min-w-0 gap-1" testID={"raw-messages-" + props.operation}>
      <Text role="header" accessibilityLevel={3} class="text-sm font-semibold text-foreground">Raw messages</Text>
      <Text class="truncate font-mono text-xs text-muted-foreground">{props.operation}</Text>
      <If when={hint()}>
        <Text class="text-xs text-muted-foreground">{hint()}</Text>
      </If>
      <Each of={page()?.events ?? []} key={(event) => event.seq}>
        {(event) => <RawDisclosure operation={props.operation} runtime={page()?.runtime ?? null} event={event()} />}
      </Each>
      <If when={state().busy}>
        <Text accessibilityLiveRegion="polite" class="text-xs text-muted-foreground">Loading raw messages…</Text>
      </If>
      <If when={state().failed}>
        <Text accessibilityLiveRegion="polite" class="text-xs text-destructive">Could not load raw messages.</Text>
      </If>
      <If when={state().failed || page()?.capture_status === "recorded" || page()?.capture_status === "not_recorded"}>
        <ActionButton
          label={state().failed ? "Retry raw messages" : page()?.next_after ? "Load more raw messages" : "Check for new messages"}
          disabled={state().busy}
          onPress={() => void reader.read()}
          size="compact"
          variant="secondary"
        />
      </If>
    </View>
  );
}
