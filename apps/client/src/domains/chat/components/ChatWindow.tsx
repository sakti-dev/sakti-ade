import { signal, View, type JSX } from "nsh";
import { chatInset, ChatTimeline } from "./ChatTimeline";

export function ChatWindow<T>(props: {
  turns: readonly T[];
  keyOf: (turn: T) => string;
  renderTurn: (turn: () => T) => JSX.Element;
  transcriptId: string;
  label: string;
  composerId: string;
  composer?: JSX.Element;
  showComposer: boolean;
  checkpoint?: JSX.Element;
  introduction?: JSX.Element;
  empty?: JSX.Element;
}) {
  const dockHeight = signal(0);
  return (
    <View class="relative min-h-0 flex-1">
      <ChatTimeline
        turns={props.turns}
        keyOf={props.keyOf}
        renderTurn={props.renderTurn}
        testID={props.transcriptId}
        label={props.label}
        clearance={props.showComposer ? dockHeight() : 12}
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
            {props.composer}
          </View>
        </View>
      </If>
    </View>
  );
}
