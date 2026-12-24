import { cleanup, signal, Text, View, type JSX } from "nsh";
import { Button, TextView } from "nsh/base";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import { ActionButton } from "~/shared/ui/plan-controls";
import { record } from "~/domains/mission/wire";
import { deliveryLabel, reasonLabel, transitionLabel } from "./continuity-labels";
import { isOperationId, loadOperation, type OperationContext } from "./context-api";
import { useOperationContext, type ContextTurn } from "./useConversationContext";

import { RawMessages } from "./RawMessages";

export function contextDate(ms?: number | null) {
  return ms ? new Date(ms).toLocaleString() : undefined;
}

export function RawJson(props: { value: unknown }) {
  return (
    <TextView
      markdown={"\x60\x60\x60json\n" + JSON.stringify(props.value, null, 2) + "\n\x60\x60\x60"}
      options={{ html: false, images: false }}
      selectable
      class="min-w-0 font-mono text-xs text-foreground"
    />
  );
}

function Entry(props: {
  label: string;
  identity?: string;
  time?: string;
  content: JSX.Element;
  onToggle?: (open: boolean) => void;
  testID?: string;
}) {
  const open = signal(false);
  return (
    <View class="border-b border-workspace-outline">
      <Button
        testID={props.testID}
        expanded={open()}
        accessibilityLabel={props.label}
        class="min-h-9 min-w-0 flex-row items-center gap-3 px-3 py-1.5 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
        onPress={() => {
          open.update((shown) => !shown);
          props.onToggle?.(open());
        }}
      >
        <Text class="shrink-0 text-sm font-medium text-foreground">{props.label}</Text>
        <Text class="min-w-0 flex-1 truncate font-mono text-xs text-muted-foreground">
          {props.identity}
        </Text>
        <If when={props.time}>
          <Text class="shrink-0 text-xs text-muted-foreground">{props.time}</Text>
        </If>
        <DisclosureChevron expanded={open()} />
      </Button>
      <If when={open()}>
        <View class="min-w-0 gap-2 border-t border-workspace-outline bg-background px-3 py-2">
          {props.content}
        </View>
      </If>
    </View>
  );
}

function OperationDetails(props: { operation: string; data: OperationContext }) {
  const controller = new AbortController();
  cleanup(() => controller.abort());
  const extra = signal<OperationContext[]>([]);
  const busy = signal(false);
  const failed = signal(false);
  const piInstructions = () => {
    const capture = props.data.capture;
    const input = capture?.adapter_input;
    return record(input) && input.instruction_delivery === "pi_system_prompt"
      ? capture?.host_instructions
      : undefined;
  };
  const capture = () => props.data.capture;
  const delivery = () => deliveryLabel(capture()?.instruction_delivery);
  const reason = () =>
    reasonLabel(capture()?.instruction_delivery, capture()?.instruction_refresh_reason);
  const transition = () => transitionLabel(capture()?.session_transition);
  const cursor = () => (extra().length ? extra().at(-1)?.next : props.data.next);
  const tools = () => {
    const unique = new Map(props.data.tools.map((tool) => [tool.id, tool]));
    for (const page of extra()) for (const tool of page.tools) unique.set(tool.id, tool);
    return [...unique.values()].sort((left, right) => left.id - right.id);
  };
  async function more() {
    const after = cursor();
    if (!after || busy()) return;
    busy.set(true);
    failed.set(false);
    try {
      const page = await loadOperation(props.operation, controller.signal, after);
      if (!page) throw new Error("Missing tool page");
      if (!controller.signal.aborted) extra.update((pages) => [...pages, page]);
    } catch {
      if (!controller.signal.aborted) failed.set(true);
    } finally {
      if (!controller.signal.aborted) busy.set(false);
    }
  }
  return (
    <>
      <If when={delivery()}>
        <Entry
          label="Instruction delivery"
          identity={delivery()}
          time={contextDate(capture()?.captured_ms)}
          content={
            <>
              <Text class="text-sm text-foreground">{delivery()}</Text>
              <If when={reason()}>
                <Text class="text-xs text-muted-foreground">{reason()}</Text>
              </If>
              <If when={transition()}>
                <Text class="text-xs text-muted-foreground">{"Session: " + transition()}</Text>
              </If>
            </>
          }
        />
      </If>
      <If when={piInstructions()}>
        {(instructions) => (
          <Entry
            label="Pi system instructions"
            content={
              <TextView
                markdown={instructions()}
                options={{ html: false, images: false }}
                selectable
                class="min-w-0 text-xs text-foreground"
              />
            }
          />
        )}
      </If>
      <If when={props.data.capture?.adapter_input != null}>
        <Entry
          label="Prepared runtime input"
          content={<RawJson value={props.data.capture?.adapter_input} />}
        />
      </If>
      <If when={props.data.capture?.adapter_input == null}>
        <Text class="text-xs text-muted-foreground">No adapter input was recorded.</Text>
      </If>
      <Each of={tools()} key={(tool) => tool.id}>
        {(tool) => (
          <Entry
            label={tool().name}
            identity={tool().status}
            time={contextDate(tool().started_ms)}
            content={<RawJson value={tool()} />}
          />
        )}
      </Each>
      <If when={props.data.transcript?.error}>
        <Entry label="Runtime outcome" content={<RawJson value={props.data.transcript} />} />
      </If>
      <If when={cursor()}>
        <View class="flex-row items-center gap-2">
          <ActionButton
            label={busy() ? "Loading tool calls…" : "Load more tool calls"}
            disabled={busy()}
            onPress={() => void more()}
            size="compact"
            variant="secondary"
          />
          <If when={failed()}>
            <Text class="text-xs text-muted-foreground" accessibilityLiveRegion="polite">
              Could not load more tool calls.
            </Text>
          </If>
        </View>
      </If>
    </>
  );
}

export function ContextHistoryTurn(props: {
  turn: ContextTurn;
  operation?: string;
  author: string;
  enabled: () => boolean;
}) {
  const open = signal(false);
  const operation = useOperationContext(
    () => props.operation,
    () => props.turn.status,
    () => props.enabled() && open(),
  );
  const data = () => {
    const result = operation();
    return result?.id === props.operation ? result?.value : undefined;
  };
  const firstOperation = () => props.turn.operationId ?? props.turn.id;
  const id = () => props.turn.continuationIds?.length
    ? firstOperation()
    : props.operation ?? props.turn.id;
  const rawOperations = () => {
    if (!props.enabled() || !open()) return [];
    const ids = props.turn.continuationIds?.length
      ? [firstOperation(), ...props.turn.continuationIds]
      : [props.operation];
    return [...new Set(ids.filter(isOperationId))];
  };
  return (
    <>
      <If when={props.turn.userText}>
        <Entry
          label="User"
          identity={id()}
          time={contextDate(props.turn.activity?.started_ms)}
          content={<RawJson value={{ role: "user", text: props.turn.userText }} />}
        />
      </If>
      <If when={props.operation || props.turn.activity}>
        <Entry
          label="Runtime input and tools"
          testID={"runtime-details-" + id()}
          identity={id()}
          time={contextDate(props.turn.activity?.started_ms)}
          onToggle={open.set}
          content={
            <>
              <Each of={rawOperations()} key={(op) => op}>
                {(op) => <RawMessages operation={op()} status={props.turn.status} />}
              </Each>
              <If when={operation.loading() && data() === undefined}>
                <Text class="text-xs text-muted-foreground" accessibilityLiveRegion="polite">
                  Loading runtime details…
                </Text>
              </If>
              <If when={operation.error()}>
                <Text class="text-xs text-muted-foreground">Could not load runtime details.</Text>
              </If>
              <If when={data()}>
                {(details) => (
                  <Each of={props.operation ? [props.operation] : []} key={(op) => op}>
                    {(op) => <OperationDetails operation={op()} data={details()} />}
                  </Each>
                )}
              </If>
              <If when={data() === null || !props.operation}>
                <Text class="text-xs text-muted-foreground">No runtime capture for this turn.</Text>
              </If>
              <Each
                of={(props.turn.activity?.calls ?? []).filter(
                  (call) => !data()?.tools.some((tool) => tool.name === call.name),
                )}
                key={(call) => call.ordinal}
              >
                {(call) => (
                  <Entry
                    label={call().name ?? call().kind}
                    identity={call().status}
                    content={<RawJson value={call()} />}
                  />
                )}
              </Each>
            </>
          }
        />
      </If>
      <If when={props.turn.reply || props.turn.status !== "completed"}>
        <Entry
          label={props.author}
          identity={props.turn.status === "completed" ? id() : props.turn.status + " · " + id()}
          time={contextDate(props.turn.activity?.ended_ms)}
          content={
            <RawJson
              value={{ role: "assistant", status: props.turn.status, text: props.turn.reply }}
            />
          }
        />
      </If>
    </>
  );
}
