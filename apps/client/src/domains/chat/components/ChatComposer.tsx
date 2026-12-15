import { signal, Text, View } from "nsh";
import { Button, Input } from "nsh/base";

export function ChatComposer(props: {
  inputId: string;
  label: string;
  value: string;
  canSend: boolean;
  onChange: (value: string) => void;
  onSend: () => void;
}) {
  const fieldHeight = signal(53);
  const focused = signal(false);

  return (
    <View
      class={
        "gap-[6px] rounded-2xl border bg-composer px-[9px] pb-2 pt-3 " +
        (focused() ? "border-input" : "border-border")
      }
    >
      <Input
        testID={props.inputId}
        accessibilityLabel={props.label}
        placeholder="Ask anything…"
        multiline
        returnKeyType="send"
        submitBehavior="submit"
        value={props.value}
        style={{ height: fieldHeight() }}
        class="w-full bg-transparent px-[6px] py-0 text-sm leading-5 text-foreground placeholder:text-muted-foreground"
        onFocus={() => focused.set(true)}
        onBlur={() => focused.set(false)}
        onContentSizeChange={({ size }) =>
          fieldHeight.set(Math.min(116, Math.max(53, size.height)))
        }
        onChange={({ value }) => props.onChange(value)}
        onSubmit={props.onSend}
      />
      <View class="flex-row justify-end">
        <Button
          accessibilityLabel="Send"
          disabled={!props.canSend}
          class="size-8 items-center justify-center rounded-full bg-primary hover:bg-primary/85 active:bg-primary/75 disabled:bg-muted focus-visible:ring-2 focus-visible:ring-ring motion-safe:transition-colors motion-safe:duration-150"
          onPress={props.onSend}
        >
          <Text
            class={
              props.canSend ? "text-lg text-primary-foreground" : "text-lg text-muted-foreground"
            }
          >
            ↑
          </Text>
        </Button>
      </View>
    </View>
  );
}
