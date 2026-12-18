import { keymap, signal, Text, View, windowSize, type ViewRef } from "nsh";
import { Button } from "nsh/base";
import { SearchField } from "~/shared/ui/SearchField";

const sections = [
  { id: "providers", label: "Providers", terms: "agent runtime model install sign in default" },
  { id: "skills", label: "Skills", terms: "catalog install discover enabled skills.sh" },
  { id: "terminal", label: "Terminal", terms: "appearance font family shell monospace" },
] as const;

export type SettingsSection = (typeof sections)[number]["id"];

export function SettingsSidebar(props: {
  section: SettingsSection;
  onChange: (section: SettingsSection) => void;
  onBack: () => void;
}) {
  const query = signal("");
  let search: ViewRef | undefined;
  const matches = () => {
    const terms = query().trim().toLowerCase().split(/\s+/);
    return sections.filter((section) =>
      terms.every((term) => (section.label.toLowerCase() + " " + section.terms).includes(term)),
    );
  };

  keymap.bind("mod+f", () => search?.focus(), { when: "always", overFocused: true });

  return (
    <View
      class="shrink-0 gap-2 px-3 pb-3"
      style={{ width: Math.min(305, Math.max(142, windowSize().width * 0.21)) }}
    >
      <Button
        accessibilityLabel="Back to workspace"
        class="min-h-9 flex-row items-center gap-2 rounded-md px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
        onPress={props.onBack}
      >
        <Text class="text-base text-muted-foreground">←</Text>
        <Text class="min-w-0 flex-1 text-sm text-foreground">Back to workspace</Text>
      </Button>
      <SearchField
        label="Search settings"
        value={query()}
        onChange={query.set}
        inputRef={(node) => {
          search = node;
        }}
      />
      <View class="gap-1">
        <Each of={matches()} key={(section) => section.id}>
          {(section) => (
            <Button
              accessibilityLabel={section().label + " settings"}
              selected={props.section === section().id}
              class={
                "min-h-9 flex-row items-center gap-2 rounded-md px-2 focus-visible:ring-2 focus-visible:ring-ring motion-safe:transition-colors motion-safe:duration-[120ms] " +
                (props.section === section().id ? "bg-accent" : "hover:bg-muted")
              }
              onPress={() => props.onChange(section().id)}
            >
              <View
                class={
                  "h-4 w-0.5 rounded-full " +
                  (props.section === section().id ? "bg-primary" : "bg-transparent")
                }
              />
              <Text class="text-sm text-foreground">{section().label}</Text>
            </Button>
          )}
        </Each>
        <If when={!matches().length}>
          <Text class="px-2 py-1 text-xs text-muted-foreground">No matching settings.</Text>
        </If>
      </View>
      <View class="flex-1" />
      <Text class="px-2 text-xs text-muted-foreground">Local Host</Text>
    </View>
  );
}
