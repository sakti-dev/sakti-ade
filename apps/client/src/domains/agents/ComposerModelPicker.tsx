import { colorScheme, computed, Image, Scroll, Text, View, windowSize } from "nsh";
import { Button, Command, Radio, RadioGroup, Tab, Tabs, Toggle, ToggleGroup } from "nsh/base";
import { Tooltip } from "~/shared/ui/Tooltip";
import theme from "~/theme.json";
import { InWindowPopover } from "~/shared/ui/InWindowPopover";
import { optionLabel, useModelPicker } from "./useModelPicker";
import type { AgentSelection } from "~/contracts/agent-selection";
import type { AgentOption } from "./api";
import antigravityLogo from "./icons/antigravity.svg";
import codexLogo from "./icons/codex.svg";
import mistralVibeLogo from "./icons/mistral-vibe.svg";
import piLogo from "./icons/pi.svg";

type Picker = ReturnType<typeof useModelPicker>;
const runtimeLogos = new Map([
  ["antigravity", antigravityLogo],
  ["codex", codexLogo],
  ["mistral-vibe", mistralVibeLogo],
  ["pi", piLogo],
]);
const utilityIcons: Record<string, string> = {
  favorites: "m12 3 2.8 5.7 6.2.9-4.5 4.4 1 6.2L12 16.3l-5.5 2.9 1-6.2-4.5-4.4 6.2-.9z",
  search: "M16 10a6 6 0 1 1-12 0 6 6 0 0 1 12 0Zm-2 4 6 6",
};
const runtimeIcon = "M3 5h18v14H3zM7 9l3 3-3 3m6 0h4";
const runtimeNames = new Map([
  ["codex", "Codex"],
  ["pi", "Pi"],
  ["antigravity", "Google Antigravity"],
  ["mistral-vibe", "Mistral Vibe"],
]);
export function providerDisplayName(id: string) {
  return runtimeNames.get(id) ?? id;
}
const rowClass =
  "h-8 min-w-0 flex-row items-center justify-between gap-2 rounded-md px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring";
const isSpeedToggle = ({ option_id, values }: AgentOption) =>
  option_id === "speed" &&
  values.length === 2 &&
  values.includes("standard") &&
  values.includes("fast");

function Icon(props: { name: string; filled?: boolean }) {
  const src = () => {
    const logo = runtimeLogos.get(props.name);
    if (logo) return logo;
    const colors = theme.cssVars[colorScheme()];
    const stroke = props.filled ? colors.warning : colors["muted-foreground"];
    const path = Object.hasOwn(utilityIcons, props.name) ? utilityIcons[props.name] : runtimeIcon;
    return (
      "data:image/svg+xml," +
      encodeURIComponent(
        `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="${path}" stroke="${stroke}" fill="${props.filled ? stroke : "none"}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
      )
    );
  };
  const tint = () =>
    props.name === "codex" || props.name === "pi"
      ? theme.cssVars[colorScheme()].foreground
      : undefined;
  return (
    <Image
      src={src()}
      fadeDuration={0}
      accessible={false}
      class="size-4 shrink-0 object-contain"
      style={{ tintColor: tint() }}
    />
  );
}

function RuntimeTab(props: { picker: Picker; id: string; label: string }) {
  return (
    <Tooltip placement="right" label={props.label}>
      <Tab
        accessibilityLabel={props.label}
        selected={props.picker.filter() === props.id}
        class="h-8 w-8 shrink-0 items-center justify-center rounded-md hover:bg-muted selected:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
        onPress={() => props.picker.chooseFilter(props.id)}
      >
        <Icon name={props.id} />
      </Tab>
    </Tooltip>
  );
}

function ModelOptions(props: { picker: Picker; compact: boolean }) {
  const picker = props.picker;
  const options = () =>
    picker.selected()?.agent.options.filter((option) => !isSpeedToggle(option)) ?? [];
  return (
    <Scroll
      class={
        props.compact
          ? "max-h-28 border-t border-border px-2.5"
          : "w-40 shrink-0 border-l border-border px-2.5"
      }
    >
      <If
        when={picker.selected()}
        else={
          <Text class="py-3 text-xs text-muted-foreground">Select a model to see its options.</Text>
        }
      >
        <If when={options().length === 0}>
          <Text class="py-3 text-xs text-muted-foreground">
            This runtime uses its default options.
          </Text>
        </If>
        <Each of={options()} key={(option) => option.option_id}>
          {(option) => (
            <View class="pb-2">
              <Text class="border-b border-border py-2 text-xs font-medium text-muted-foreground">
                {option().option_id === "reasoning_effort" ? "Reasoning" : option().name}
              </Text>
              <RadioGroup accessibilityLabel={option().name}>
                <Each of={[undefined, ...option().values]} key={(value) => value ?? ""}>
                  {(value) => {
                    const checked = () =>
                      picker.selection()?.configuration.options[option().option_id] === value();
                    return (
                      <Radio
                        checked={checked()}
                        class={rowClass}
                        onChange={() => picker.chooseOption(option().option_id, value())}
                      >
                        <Text class="text-sm text-foreground">
                          {value() === undefined ? "Default" : optionLabel(value() ?? "")}
                        </Text>
                        <If when={checked()}>
                          <Text accessible={false} class="text-xs text-primary">
                            ✓
                          </Text>
                        </If>
                      </Radio>
                    );
                  }}
                </Each>
              </RadioGroup>
            </View>
          )}
        </Each>
      </If>
    </Scroll>
  );
}

export function ComposerModelPicker(props: {
  picker: Picker;
  disabled?: boolean;
  defaultSelection?: AgentSelection | null;
  readOnly?: boolean;
  settings?: boolean;
  onOpenChange?: (open: boolean) => void;
}) {
  const picker = props.picker;
  const setOpen = (open: boolean) => (props.onOpenChange ?? picker.setOpen)(open);
  const compact = () => windowSize().width < 640;
  const configuration = () => (picker.selection() ?? props.defaultSelection)?.configuration;
  const summary = computed(() => {
    const selected = configuration();
    if (!selected) {
      const label = props.readOnly ? "Model unavailable" : "Choose model";
      return { text: label, label };
    }
    const runtime = picker.agents().find((agent) => agent.agent_id === selected.agent_id);
    const options = selected.options;
    const effort =
      options.reasoning_effort ??
      options.thought_level ??
      options.thinking_level ??
      options.effort ??
      options.thinking;
    const model = runtime?.models.find((model) => model.model_id === selected.model);
    const text = [model?.name ?? selected.model, effort && optionLabel(effort)]
      .filter(Boolean)
      .join(" ");
    const name = runtime?.name ?? providerDisplayName(selected.agent_id);
    const fullLabel = props.settings
      ? [
          name,
          model?.name ?? selected.model ?? "Runtime default model",
          effort && optionLabel(effort),
        ]
          .filter(Boolean)
          .join(" · ")
      : [name, text].filter(Boolean).join(" · ");
    return { text: props.settings ? fullLabel : text, label: fullLabel };
  });
  const speed = () => picker.selected()?.agent.options.find(isSpeedToggle);
  return (
    <InWindowPopover
      width={550}
      align={props.settings ? "start" : undefined}
      side={props.settings ? "below" : undefined}
      label={"Model and runtime: " + summary().label}
      disabled={props.disabled || props.readOnly}
      open={picker.open()}
      onOpenChange={setOpen}
      triggerClass={
        "min-w-0 flex-row items-center gap-1.5 rounded-md hover:bg-muted aria-expanded:bg-muted focus-visible:ring-2 focus-visible:ring-ring " +
        (props.settings
          ? "h-10 w-full max-w-[550px] border border-input bg-background px-3"
          : "h-[29px] max-w-52 px-1.5")
      }
      trigger={
        <>
          <Icon name={configuration()?.agent_id ?? "runtime"} />
          <If when={summary().text}>
            {(text) => (
              <Text
                class={
                  props.settings
                    ? "min-w-0 truncate text-sm text-foreground"
                    : "min-w-0 truncate text-xs text-muted-foreground"
                }
              >
                {text()}
              </Text>
            )}
          </If>
        </>
      }
    >
      <View class={compact() ? "min-h-0" : "h-[274px] min-h-0 flex-row"}>
        <View class="min-h-0 min-w-0 flex-1 flex-row">
          <Tabs
            orientation="vertical"
            accessibilityLabel="Filter by runtime"
            class="w-10 shrink-0 items-center gap-0.5 border-r border-border py-1.5"
          >
            <RuntimeTab picker={picker} id={picker.favoriteFilter} label="Favorites" />
            <View class="my-0.5 h-px w-6 bg-border" />
            <Each of={picker.agents()} key={(agent) => agent.agent_id}>
              {(agent) => <RuntimeTab picker={picker} id={agent().agent_id} label={agent().name} />}
            </Each>
          </Tabs>
          <View class="min-h-0 min-w-0 flex-1 px-2.5 py-1.5">
            <Command
              accessibilityLabel="Models"
              searchAccessibilityLabel="Search models"
              placeholder="Search models…"
              autoFocus
              loading={picker.loading()}
              query={picker.query()}
              filterable={false}
              onQueryChange={({ query }) => picker.query.set(query)}
              onCancel={() => setOpen(false)}
              onSelect={({ id }) => picker.select(id)}
              items={picker.rows().map((row) => ({
                id: row.id,
                label: row.model.name,
                disabled: row.disabled,
                shortcut: row.shortcut,
                checked: picker.selected()?.id === row.id,
              }))}
              searchPrefix={<Icon name="search" />}
              searchBarClass="h-8 flex-row items-center gap-1.5 border-b border-border"
              searchClass="min-w-0 flex-1 bg-transparent text-sm text-foreground"
              listClass="max-h-[224px] pt-1"
              itemClass="group h-8 rounded-md px-1.5 hover:bg-muted focus:bg-muted checked:bg-selected disabled:opacity-50"
              empty={
                <Text class="py-2 text-xs text-muted-foreground">
                  {picker.failed() ? "Couldn’t load models." : "No models found."}
                </Text>
              }
              renderItem={(entry) => (
                <View class="min-w-0 flex-1 flex-row items-center gap-1.5">
                  <Icon
                    name={
                      picker.rows().find((row) => row.id === entry.id)?.agent.agent_id ?? "runtime"
                    }
                  />
                  <Text class="min-w-0 flex-1 truncate text-sm text-foreground">{entry.label}</Text>
                  <If when={entry.checked}>
                    <Text accessible={false} class="text-xs text-primary">
                      ✓
                    </Text>
                  </If>
                  <Button
                    accessibilityLabel={`${picker.favorites().includes(entry.id) ? "Unfavorite" : "Favorite"} ${entry.label}`}
                    class="size-6 items-center justify-center rounded-md hover:bg-popover focus-visible:ring-2 focus-visible:ring-ring"
                    onPress={() => picker.toggleFavorite(entry.id)}
                  >
                    <Icon name="favorites" filled={picker.favorites().includes(entry.id)} />
                  </Button>
                  <If when={entry.shortcutLabel}>
                    <Text class="rounded bg-muted px-1 text-[10px] text-muted-foreground">
                      {entry.shortcutLabel}
                    </Text>
                  </If>
                </View>
              )}
            />
            <If when={picker.failed()}>
              <Button class={rowClass} onPress={() => void picker.load()}>
                <Text class="text-xs text-foreground">Retry</Text>
              </Button>
            </If>
          </View>
        </View>
        <ModelOptions picker={picker} compact={compact()} />
      </View>
      <View class="min-h-9 flex-row items-center justify-between gap-2 border-t border-border px-2.5 py-1.5">
        <If when={speed()}>
          {(option) => (
            <ToggleGroup
              axis="horizontal"
              accessibilityLabel="Speed"
              class="flex-row rounded-md bg-composer p-0.5"
            >
              <Each of={["standard", "fast"]}>
                {(value) => (
                  <Toggle
                    pressed={
                      (picker.selection()?.configuration.options[option().option_id] ??
                        "standard") === value()
                    }
                    onChange={() => picker.chooseOption(option().option_id, value())}
                    class="rounded px-2 py-1 aria-pressed:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
                  >
                    <Text class="text-xs text-foreground">{optionLabel(value())}</Text>
                  </Toggle>
                )}
              </Each>
            </ToggleGroup>
          )}
        </If>
        <Button
          disabled={!picker.selection()}
          class="ml-auto h-7 rounded-md px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
          onPress={() => picker.selection.set(null)}
        >
          <Text class="text-xs text-muted-foreground">
            {props.settings ? "Clear default" : "Reset model"}
          </Text>
        </Button>
      </View>
    </InWindowPopover>
  );
}
