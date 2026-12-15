import { Text, View } from "nsh";
import { Input, Select } from "nsh/base";

export interface Choice {
  value: string;
  title: string;
  disabled?: boolean;
}
export function ChoiceField(props: {
  label: string;
  items: Choice[];
  value: string | null;
  disabled: boolean;
  onChange: (value: string) => void;
}) {
  return (
    <Select
      accessibilityLabel={props.label}
      items={props.items}
      value={props.value}
      disabled={props.disabled}
      onChange={({ value }) => {
        if (value !== null) props.onChange(value);
      }}
      popupClass="rounded-(--radius) border border-border bg-popover p-1 text-popover-foreground shadow-md motion-safe:transition-all motion-safe:duration-180"
      popupStartingClass="opacity-0"
      popupEndingClass="opacity-0"
      itemClass="rounded-sm px-3 py-2 text-sm focus:bg-accent focus:text-accent-foreground selected:font-semibold disabled:opacity-50"
      trigger={
        <View class="rounded-(--radius) border border-input px-3 py-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50">
          <Text class="text-sm text-foreground">
            {props.label +
              ": " +
              (props.items.find((i) => i.value === props.value)?.title ?? "Choose")}
          </Text>
        </View>
      }
    />
  );
}
export function ProfileNameField(props: {
  value: string;
  onChange: (v: string) => void;
  onSubmit: () => void;
  disabled: boolean;
}) {
  return (
    <Input
      accessibilityLabel="Profile name"
      placeholder="Profile name"
      value={props.value}
      disabled={props.disabled}
      class="rounded-(--radius) border border-input bg-background px-3 py-2 text-sm text-foreground focus-visible:ring-2 focus-visible:ring-ring"
      onChange={({ value }) => props.onChange(value)}
      onSubmit={props.onSubmit}
      returnKeyType="done"
    />
  );
}
