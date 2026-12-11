import { Text } from "nsh";
import { Button, Input } from "nsh/base";

export function ActionButton(props: { label: string; disabled?: boolean; onPress: () => void }) {
  return (
    <Button
      class="rounded-(--radius) bg-primary px-4 py-2 hover:bg-primary/85 active:bg-primary/75 motion-safe:active:scale-[0.97] motion-safe:transition-all motion-safe:duration-180 motion-safe:ease-out focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
      disabled={props.disabled}
      onPress={() => props.onPress()}
    >
      <Text class="text-sm font-medium text-primary-foreground">{props.label}</Text>
    </Button>
  );
}

export function MessageInput(props: { value: string; onChange: (value: string) => void; onSubmit: () => void }) {
  return (
    <Input
      testID="plan-message"
      accessibilityLabel="Message Plan"
      placeholder="Message Plan"
      class="min-w-0 flex-1 rounded-(--radius) border border-input bg-background px-3 py-2 text-sm text-foreground focus-visible:ring-2 focus-visible:ring-ring"
      value={props.value}
      onChange={({ value }) => props.onChange(value)}
      onSubmit={() => props.onSubmit()}
      returnKeyType="send"
    />
  );
}
