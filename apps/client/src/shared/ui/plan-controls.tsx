import { Text, View } from "nsh";
import { Button, Checkbox } from "nsh/base";

export function ActionButton(props: {
  label: string;
  disabled?: boolean;
  variant?: "secondary" | "danger";
  size?: "compact";
  onPress: () => void;
}) {
  return (
    <Button
      class={
        "rounded-(--radius) motion-safe:active:scale-[0.97] motion-safe:transition-all motion-safe:duration-180 motion-safe:ease-out focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50 " +
        (props.variant === "secondary"
          ? "border border-input bg-muted hover:bg-accent "
          : props.variant === "danger"
            ? "border border-destructive/50 hover:bg-destructive/10 active:bg-destructive/20 "
            : "bg-primary hover:bg-primary/85 active:bg-primary/75 ") +
        (props.size === "compact" ? "px-2 py-1" : props.variant ? "px-3 py-1.5" : "px-4 py-2")
      }
      disabled={props.disabled}
      onPress={() => props.onPress()}
    >
      <Text
        class={
          props.variant === "secondary"
            ? "text-xs font-medium text-foreground"
            : props.variant === "danger"
              ? "text-xs font-medium text-destructive"
              : (props.size === "compact" ? "text-xs" : "text-sm") +
                " font-medium text-primary-foreground"
        }
      >
        {props.label}
      </Text>
    </Button>
  );
}

export function ProjectOption(props: {
  name: string;
  path: string;
  checked: boolean;
  disabled: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <Checkbox
      accessibilityLabel={`Include ${props.name}, ${props.path}`}
      checked={props.checked}
      disabled={props.disabled}
      onChange={({ checked }) => props.onChange(checked)}
      class="flex-row items-center gap-2 rounded-(--radius) px-2 py-1 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
      indicatorClass="size-4 items-center justify-center rounded-sm border border-input checked:border-primary checked:bg-primary"
      indicator={<Text class="text-xs text-primary-foreground">{props.checked ? "✓" : ""}</Text>}
    >
      <View class="min-w-0 flex-1">
        <Text class="text-sm text-foreground">{props.name}</Text>
        <Text class="text-xs text-muted-foreground">{props.path}</Text>
      </View>
    </Checkbox>
  );
}
