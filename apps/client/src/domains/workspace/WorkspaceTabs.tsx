import { Scroll, Text, View, type ViewRef } from "nsh";
import { Button, Tab, Tabs } from "nsh/base";
import { Tooltip } from "~/shared/ui/Tooltip";

type Item = { id: string; label: string; description: string; closable?: boolean };

export function WorkspaceTabs(props: {
  items: Item[];
  label?: string;
  selected: string | null;
  onSelect: (id: string) => void;
  onClose: (id: string) => void;
  onEmpty: () => void;
}) {
  const triggers = new Map<string, ViewRef>();
  function close(item: Item) {
    if (item.closable === false) return;
    const { id } = item;
    triggers.delete(id);
    props.onClose(id);
    queueMicrotask(() => {
      if (props.selected) triggers.get(props.selected)?.focus();
      else props.onEmpty();
    });
  }
  return (
    <Scroll horizontal scrollbar={false} class="h-9 min-w-0 shrink-0 bg-dock">
      <Tabs
        orientation="horizontal"
        accessibilityLabel={props.label ?? "Repository tabs"}
        class="h-9 flex-row gap-1"
      >
        <Each of={props.items} key={(item) => item.id}>
          {(item) => (
            <View
              onMouseUp={({ button }) => {
                if (button === "middle") close(item());
              }}
              class={
                "relative h-9 shrink-0 flex-row items-center overflow-hidden rounded-t-lg " +
                (props.selected === item().id ? "bg-background" : "hover:bg-muted")
              }
            >
              <If when={props.selected === item().id}>
                <View class="pointer-events-none absolute inset-x-1 top-0 h-0.5 bg-linear-to-r from-transparent via-primary/35 to-transparent" />
              </If>
              <Tooltip placement="bottom" label={item().description}>
                <Tab
                  ref={(node) => triggers.set(item().id, node)}
                  accessibilityLabel={item().description}
                  selected={props.selected === item().id}
                  class="h-full max-w-48 justify-center px-3 focus-visible:ring-2 focus-visible:ring-ring"
                  onPress={() => props.onSelect(item().id)}
                >
                  <Text
                    class={`truncate text-xs ${props.selected === item().id ? "text-foreground" : "text-muted-foreground"}`}
                  >
                    {item().label}
                  </Text>
                </Tab>
              </Tooltip>
              <If when={item().closable !== false}>
                <Button
                  accessibilityLabel={"Close " + item().description}
                  class="mr-2 size-5 shrink-0 items-center justify-center rounded-full hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
                  onPress={() => close(item())}
                >
                  <Text class="text-sm leading-none text-muted-foreground">×</Text>
                </Button>
              </If>
            </View>
          )}
        </Each>
      </Tabs>
    </Scroll>
  );
}
