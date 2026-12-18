import { Text, View } from "nsh";
import { Button, Switch, Tab, Tabs } from "nsh/base";
import { DisclosureChevron } from "./DisclosureChevron";

export function SettingsTabs<T extends string>(props: {
  label: string;
  options: readonly { id: T; label: string }[];
  value: T;
  onChange: (id: T) => void;
}) {
  return (
    <Tabs
      orientation="horizontal"
      accessibilityLabel={props.label}
      class="self-start flex-row gap-1 rounded-lg border border-workspace-outline bg-dock p-1"
    >
      <Each of={props.options} key={(option) => option.id}>
        {(option) => (
          <Tab
            selected={props.value === option().id}
            onPress={() => props.onChange(option().id)}
            class="h-7 justify-center rounded-md px-3 hover:bg-muted selected:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
          >
            <Text class="text-xs font-medium text-foreground">{option().label}</Text>
          </Tab>
        )}
      </Each>
    </Tabs>
  );
}

export function SettingsDisclosure(props: {
  label: string;
  detail?: string;
  expanded: boolean;
  onPress: () => void;
}) {
  return (
    <Button
      expanded={props.expanded}
      onPress={props.onPress}
      class="min-h-10 min-w-0 flex-row items-center gap-2 rounded-md px-3 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
    >
      <DisclosureChevron expanded={props.expanded} />
      <View class="min-w-0 flex-1">
        <Text class="text-sm font-medium text-foreground">{props.label}</Text>
        <If when={!!props.detail}>
          <Text class="text-xs text-muted-foreground">{props.detail}</Text>
        </If>
      </View>
    </Button>
  );
}

export function SettingsSwitch(props: {
  label: string;
  checked: boolean;
  disabled: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <Switch
      accessibilityLabel={props.label}
      checked={props.checked}
      disabled={props.disabled}
      onChange={({ checked }) => props.onChange(checked)}
      class="min-h-8 justify-center rounded-md focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
      trackClass="h-[18px] w-8 justify-center rounded-full bg-input px-[3px] checked:bg-primary"
      thumbClass="size-3 rounded-full bg-foreground checked:translate-x-[14px] checked:bg-primary-foreground motion-safe:transition-transform motion-safe:duration-[120ms]"
    />
  );
}
