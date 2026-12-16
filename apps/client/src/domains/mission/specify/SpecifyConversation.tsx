import { List, signal, Text, View, windowSize, type JSX } from "nsh";
import { TextView } from "nsh/base";
import type { MissionTurn } from "~/contracts/specify";
import { ActionButton } from "~/shared/ui/plan-controls";

export type ConversationTurn = Pick<
  MissionTurn,
  "turn_id" | "origin" | "user_text" | "assistant_text" | "status"
> & { error_code: string | null };

const recovery: Record<string, string> = {
  host_interrupted: "The Host stopped before the turn finished. Partial text was kept.",
  user_cancelled: "You cancelled this turn. Partial text was kept.",
  harness_unavailable: "This runtime is unavailable. Choose an available agent for a new turn.",
  harness_auth_required: "Sign in to the selected runtime before sending another message.",
  harness_timeout: "The runtime timed out. Review the partial reply before trying again.",
  harness_failed: "The runtime stopped before it finished. The message was not resent.",
  reply_too_large: "The reply reached the output limit.",
  unsupported_configuration: "Choose a model and options supported by this runtime.",
  policy_unsupported: "This runtime cannot enforce read-only, no-tools execution.",
};

const inset = () => Math.min(42, Math.max(13, windowSize().width * 0.023));

function Turn(props: {
  turn: ConversationTurn;
  retry?: () => void;
  retryLabel?: string;
  retryBusy?: boolean;
}) {
  const waiting = () => props.turn.status === "running" || props.turn.status === "queued";
  return (
    <View class="w-full max-w-[890px] gap-4 self-center py-2">
      <If
        when={props.turn.origin === "approval"}
        else={
          <View class="max-w-[80%] self-end rounded-xl rounded-br-sm bg-composer px-3 py-2">
            <Text class="text-sm leading-5 text-foreground">{props.turn.user_text}</Text>
          </View>
        }
      >
        <View class="flex-row items-start gap-3 rounded-xl border border-border bg-card px-3 py-2">
          <View class="size-7 shrink-0 items-center justify-center rounded-lg bg-secondary">
            <Text accessible={false} class="text-sm text-primary">
              ✓
            </Text>
          </View>
          <View class="min-w-0 flex-1 gap-0.5">
            <Text class="text-sm font-semibold text-foreground">Proposal approved</Text>
            <Text class="text-xs leading-5 text-muted-foreground">{props.turn.user_text}</Text>
          </View>
        </View>
      </If>
      <If
        when={!!props.turn.assistant_text || waiting() || !!props.turn.error_code || !!props.retry}
      >
        <View class="gap-2">
          <View class="flex-row items-center gap-2">
            <View class="size-7 items-center justify-center rounded-lg bg-secondary">
              <Text accessible={false} class="text-base text-primary">
                ✧
              </Text>
            </View>
            <Text class="text-sm font-semibold text-foreground">Leader</Text>
            <If when={props.turn.status !== "completed"}>
              <Text class="text-xs text-muted-foreground">
                {waiting()
                  ? props.turn.status === "queued"
                    ? "Queued"
                    : "Working…"
                  : props.turn.status}
              </Text>
            </If>
          </View>
          <If when={!!props.turn.assistant_text}>
            <TextView
              markdown={props.turn.assistant_text}
              options={{ html: false, images: false, streaming: waiting() }}
              class="min-w-0 text-sm text-foreground"
              selectable
            />
          </If>
          <If when={props.turn.error_code}>
            {(error) => (
              <View class="rounded-xl border border-border bg-card p-3">
                <Text class="text-sm text-destructive">
                  {recovery[error()] ?? "Leader could not finish this turn."}
                </Text>
              </View>
            )}
          </If>
          <If when={props.retry}>
            <View class="items-start">
              <ActionButton
                variant="secondary"
                label={props.retryLabel ?? "Retry Leader turn"}
                disabled={props.retryBusy}
                onPress={() => props.retry?.()}
              />
            </View>
          </If>
        </View>
      </If>
    </View>
  );
}

export function SpecifyConversation(props: {
  turns: readonly ConversationTurn[];
  retry?: () => void;
  retryLabel?: string;
  retryBusy?: boolean;
  checkpoint?: JSX.Element;
  composer?: JSX.Element;
  showComposer: boolean;
}) {
  const dockHeight = signal(0);
  return (
    <View class="relative min-h-0 flex-1">
      <List
        testID="mission-transcript"
        accessibilityLabel="Mission conversation"
        inverted
        each={[...props.turns].reverse()}
        keyExtractor={(turn) => turn.turn_id}
        estimatedItemSize={150}
        class="min-h-0 flex-1"
        contentStyle={{ paddingHorizontal: inset() }}
        header={
          <View class="w-full max-w-[890px] self-center">
            {props.checkpoint}
            <View style={{ height: props.showComposer ? dockHeight() : 12 }} />
          </View>
        }
      >
        {(item) => (
          <Turn
            turn={item()}
            retry={item().origin === "approval" ? props.retry : undefined}
            retryLabel={props.retryLabel}
            retryBusy={props.retryBusy}
          />
        )}
      </List>
      <If when={props.showComposer}>
        <View
          testID="mission-composer-dock"
          class="absolute inset-x-0 bottom-0 pb-[15px] pt-[6px]"
          style={{ paddingHorizontal: inset(), pointerEvents: "box-none" }}
          onLayout={({ bounds }) => dockHeight.set(bounds.size.height)}
        >
          <View class="w-full max-w-[890px] self-center" style={{ pointerEvents: "box-none" }}>
            {props.composer}
          </View>
        </View>
      </If>
    </View>
  );
}
