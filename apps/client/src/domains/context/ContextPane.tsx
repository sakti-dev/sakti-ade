import { Scroll, Text, View, type JSX } from "nsh";
import { TextView } from "nsh/base";
import { record } from "~/domains/mission/wire";
import { deliveryLabel, reasonLabel, transitionLabel } from "./continuity-labels";
import { contextDate, ContextHistoryTurn } from "./ContextHistory";
import { type useContextSnapshot, type ContextTurn } from "./useConversationContext";

const runtimeNames: Record<string, string> = {
  antigravity: "Google Antigravity",
  codex: "Codex",
  "mistral-vibe": "Mistral Vibe",
  pi: "Pi",
};

function count(value: unknown) {
  return typeof value === "number" && Number.isFinite(value) ? value.toLocaleString() : undefined;
}

export type ContextSession = {
  title: string;
  scope?: string;
  turns: readonly ContextTurn[];
  workerAttempt?: string;
  conversationId?: string;
  visible?: boolean;
  assignment?: JSX.Element;
  references?: JSX.Element;
};

export function ContextPane(props: {
  session: ContextSession;
  enabled: () => boolean;
  snapshot: ReturnType<typeof useContextSnapshot>;
}) {
  const state = props.snapshot;
  const capture = state.capture;
  const fields = () => {
    const usage = capture()?.usage;
    const last = record(usage?.last) ? usage.last : undefined;
    const config = capture()?.selection ?? state.latest()?.selection?.configuration;
    const runtime = config && (runtimeNames[config.agent_id] ?? config.agent_id);
    const { limit, used, ratio } = state.usage();
    const percent = ratio === undefined ? undefined : Math.round(ratio * 100) + "%";
    const cached = last?.cachedInputTokens ?? last?.cacheRead;
    return [
      ["Session", props.session.title],
      [
        "Messages",
        count(
          props.session.turns.reduce(
            (n, turn) => n + Number(!!turn.userText) + Number(!!turn.reply),
            0,
          ),
        ),
      ],
      ["Runtime", runtime],
      ["Model", capture()?.effective_model ?? config?.model],
      ["Context limit", count(limit)],
      ["Context usage", percent ?? "Not reported"],
      ["Latest context tokens", count(used)],
      ["Latest input tokens", count(last?.inputTokens ?? last?.input)],
      ["Latest output tokens", count(last?.outputTokens ?? last?.output)],
      ["Latest reasoning tokens", count(last?.reasoningOutputTokens)],
      [
        "Latest cache read / write",
        cached === undefined ? undefined : count(cached) + " / " + (count(last?.cacheWrite) ?? "—"),
      ],
      ["Instruction delivery", deliveryLabel(capture()?.instruction_delivery)],
      [
        "Refresh reason",
        reasonLabel(capture()?.instruction_delivery, capture()?.instruction_refresh_reason),
      ],
      ["Native session", transitionLabel(capture()?.session_transition)],
      ["Input recorded", contextDate(capture()?.captured_ms)],
      ["Scope", props.session.scope],
    ] as const;
  };
  return (
    <Scroll
      accessibilityLabel="Prompt breakdown"
      class="min-h-0 flex-1"
      contentClass="items-center px-5 pb-6 pt-12"
    >
      <View class="w-full max-w-[1040px] gap-6">
        <View class="gap-4">
          <Text role="header" accessibilityLevel={1} class="text-lg font-semibold text-foreground">
            {props.session.title + " context"}
          </Text>
          <View class="flex-row flex-wrap gap-y-4">
            <Each of={fields().filter(([, value]) => value != null)} key={([label]) => label}>
              {(field) => (
                <View class="w-1/2 min-w-0 gap-1 pr-3">
                  <Text class="text-xs text-muted-foreground">{field()[0]}</Text>
                  <Text class="text-sm font-medium text-foreground">{field()[1]}</Text>
                </View>
              )}
            </Each>
          </View>
          <If when={state.loading()}>
            <Text class="text-xs text-muted-foreground" accessibilityLiveRegion="polite">
              Loading recorded context…
            </Text>
          </If>
          <If when={state.error()}>
            <Text class="text-xs text-muted-foreground" accessibilityLiveRegion="polite">
              Could not load recorded context. Saved chat messages are shown below.
            </Text>
          </If>
        </View>
        <View class="gap-2">
          <Text role="header" accessibilityLevel={2} class="text-sm font-semibold text-foreground">
            Host instructions
          </Text>
          <If when={capture()?.host_instructions}>
            <View class="min-w-0 rounded-md border border-workspace-outline bg-card px-3 py-2">
              <TextView
                markdown={capture()?.host_instructions ?? ""}
                options={{ html: false, images: false }}
                selectable
                class="min-w-0 text-sm text-foreground"
              />
            </View>
          </If>
          <If when={!state.loading() && !capture()?.host_instructions}>
            <Text class="text-xs text-muted-foreground">
              {!capture()?.instruction_delivery && capture()?.adapter_input != null
                ? "The instructions are part of the prepared runtime input in History."
                : "No instructions were recorded for the latest turn."}
            </Text>
          </If>
          {props.session.assignment}
        </View>
        <If when={props.session.references}>
          <View class="gap-2">
            <Text
              role="header"
              accessibilityLevel={2}
              class="text-sm font-semibold text-foreground"
            >
              References
            </Text>
            {props.session.references}
          </View>
        </If>
        <View class="gap-2">
          <Text role="header" accessibilityLevel={2} class="text-sm font-semibold text-foreground">
            History
          </Text>
          <If when={props.session.turns.length}>
            <View class="overflow-hidden rounded-md border border-workspace-outline bg-card">
              <Each
                of={props.session.turns}
                key={(turn) => JSON.stringify([props.session.conversationId ?? props.session.workerAttempt ?? props.session.title, turn.id])}
              >
                {(turn) => (
                  <ContextHistoryTurn
                    turn={turn()}
                    operation={state.operationFor(turn())}
                    enabled={props.enabled}
                    author={props.session.title}
                  />
                )}
              </Each>
            </View>
          </If>
          <If when={!props.session.turns.length}>
            <Text class="text-xs text-muted-foreground">No saved messages yet.</Text>
          </If>
        </View>
      </View>
    </Scroll>
  );
}
