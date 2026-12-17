import { List, signal, Text, View, windowSize, type JSX, type ListRef } from "nsh";
import { Button } from "nsh/base";

export function chatInset() {
  const { width } = windowSize();
  if (width <= 990) return 13;
  if (width <= 1200) return 16;
  return Math.min(42, width * 0.023);
}

export function ChatTimeline<T>(props: {
  turns: readonly T[];
  keyOf: (turn: T) => string;
  renderTurn: (turn: () => T) => JSX.Element;
  testID: string;
  label: string;
  clearance: number;
  checkpoint?: JSX.Element;
  introduction?: JSX.Element;
  empty?: JSX.Element;
}) {
  let list: ListRef | undefined;
  let measuring = false;
  const away = signal(false);
  const trailingHeight = signal(0);
  return (
    <>
      <List
        ref={(node) => {
          list = node;
        }}
        testID={props.testID}
        accessibilityLabel={props.label}
        inverted
        each={[...props.turns].reverse()}
        keyExtractor={props.keyOf}
        estimatedItemSize={150}
        class="min-h-0 min-w-0 flex-1"
        contentStyle={{ paddingHorizontal: chatInset() }}
        onScroll={() => {
          if (measuring || !list) return;
          measuring = true;
          void list
            .measureScrollPosition()
            .then((position) => {
              away.set(!!position && (position.index > 0 || position.offset > 150));
            })
            .catch(() => {})
            .finally(() => {
              measuring = false;
            });
        }}
        header={
          <View
            class="w-full max-w-[890px] self-center"
            onLayout={({ bounds }) => trailingHeight.set(bounds.size.height)}
          >
            {props.checkpoint}
            <View style={{ height: props.clearance }} />
          </View>
        }
        footer={props.introduction}
      >
        {props.renderTurn}
      </List>
      <If when={props.turns.length === 0 && !props.introduction && props.empty}>
        <View
          class="pointer-events-none absolute inset-x-0 top-0 items-center justify-center px-4"
          style={{ bottom: props.clearance }}
        >
          {props.empty}
        </View>
      </If>
      <If when={props.turns.length > 0 && away()}>
        <Button
          class="absolute right-4 rounded-full border border-input bg-popover px-3 py-1.5 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
          style={{ bottom: props.clearance + 6 }}
          onPress={() => {
            list?.scrollToIndex({ index: 0, viewOffset: trailingHeight() || props.clearance });
            away.set(false);
          }}
        >
          <Text class="text-xs font-medium text-foreground">Jump to latest</Text>
        </Button>
      </If>
    </>
  );
}
