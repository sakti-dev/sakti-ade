import { ChatContextMode } from "~/domains/context/chat-context-mode";
import { batch, computed, effect, signal, View, type JSX } from "nsh";
import { ContextPane, type ContextSession } from "~/domains/context/ContextPane";
import { ContextUsageHoverCard } from "~/domains/context/ContextUsageHoverCard";
import { useContextSnapshot } from "~/domains/context/useConversationContext";
import { chatInset, ChatTimeline } from "./ChatTimeline";
import { ActionButton } from "~/shared/ui/plan-controls";

export function ChatWindow<T>(props: {
  turns: readonly T[];
  keyOf: (turn: T) => string;
  renderTurn: (turn: () => T) => JSX.Element;
  transcriptId: string;
  label: string;
  composerId: string;
  composer?: (contextUsage?: JSX.Element) => JSX.Element;
  showComposer: boolean;
  readOnlyModel?: JSX.Element;
  checkpoint?: JSX.Element;
  introduction?: JSX.Element;
  empty?: JSX.Element;
  context?: ContextSession;
}) {
  const dockHeight = signal(0);
  const mode = ChatContextMode() ?? signal(false);
  const hasContext = computed(() => !!props.context);
  const contextOpen = () => hasContext() && mode();
  const usageOpen = signal(false);
  const contextActive = () => !!props.context && props.context.visible !== false;
  const snapshot = useContextSnapshot(
    () => props.context,
    () => contextActive() && (contextOpen() || usageOpen()),
  );
  effect(() => {
    if (!contextActive() || contextOpen()) usageOpen.set(false);
  });

  const contextUsage = () => (
    <ContextUsageHoverCard
      snapshot={snapshot}
      open={usageOpen()}
      onOpenChange={usageOpen.set}
      onDetails={() =>
        batch(() => {
          mode.set(true);
          usageOpen.set(false);
        })
      }
    />
  );
  return (
    <View class="relative min-h-0 flex-1">
      <View class={contextOpen() ? "hidden" : "relative min-h-0 flex-1"}>
        <ChatTimeline
          turns={props.turns}
          keyOf={props.keyOf}
          renderTurn={props.renderTurn}
          testID={props.transcriptId}
          label={props.label}
          clearance={
            props.showComposer ? dockHeight() : hasContext() || props.readOnlyModel ? 48 : 12
          }
          checkpoint={props.checkpoint}
          introduction={props.introduction}
          empty={props.empty}
        />
        <If when={props.showComposer}>
          <View
            testID={props.composerId}
            class="absolute inset-x-0 bottom-0 pb-[15px] pt-[6px]"
            style={{ paddingHorizontal: chatInset(), pointerEvents: "box-none" }}
            onLayout={({ bounds }) => dockHeight.set(bounds.size.height)}
          >
            <View class="w-full max-w-[890px] self-center" style={{ pointerEvents: "box-none" }}>
              {props.composer?.(hasContext() ? contextUsage() : undefined)}
            </View>
          </View>
        </If>
        <If when={!props.showComposer && (hasContext() || props.readOnlyModel)}>
          <View class="absolute bottom-3 right-4 flex-row items-center gap-1">
            {props.readOnlyModel}
            <If when={hasContext()}>{contextUsage()}</If>
          </View>
        </If>
      </View>
      <If when={contextOpen() ? props.context : undefined}>
        {(session) => (
          <ContextPane
            session={session()}
            enabled={() => contextActive() && contextOpen()}
            snapshot={snapshot}
          />
        )}
      </If>
      <If when={contextOpen()}>
        <View class="absolute right-4 top-2">
          <ActionButton
            variant="secondary"
            size="compact"
            label="Back to chat"
            onPress={() => mode.set(false)}
          />
        </View>
      </If>
    </View>
  );
}
