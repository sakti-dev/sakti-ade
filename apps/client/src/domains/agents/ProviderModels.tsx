import { signal, Text, View } from "nsh";
import { Button, Input, Switch } from "nsh/base";
import { ActionButton } from "~/shared/ui/plan-controls";
import type { AgentDescriptor, ModelPreferences } from "./api";
import {
  changeModelPreferences,
  configuredModels,
  loadLegacyFavorites,
  modelFavorite,
  modelPreferences,
  modelSaving,
  refreshModelPreferences,
} from "./model-preferences";

type Model = ReturnType<typeof configuredModels>[number];
const fieldClass =
  "min-w-0 rounded-md border border-border bg-card px-2 py-1 text-sm text-foreground focus-visible:ring-2 focus-visible:ring-ring";

export function ProviderModels(props: { agent: AgentDescriptor }) {
  const query = signal("");
  const adding = signal(false);
  const modelId = signal("");
  const issue = signal("");
  const loading = signal(true);
  const id = props.agent.agent_id;
  const prefs = () => modelPreferences(id);
  const models = () => configuredModels(props.agent);
  const visible = () => models().filter((model) => !prefs()?.hidden.includes(model.model_id));
  const hidden = () => models().filter((model) => prefs()?.hidden.includes(model.model_id));
  const busy = () => modelSaving(id);
  const customSupported = ["codex", "pi", "mistral-vibe"].includes(id);
  loadLegacyFavorites();
  function refresh() {
    loading.set(true);
    void refreshModelPreferences(id).finally(() => loading.set(false));
  }
  refresh();

  function matches(model: Model) {
    const term = query().trim().toLowerCase();
    return [model.name, model.model_id].some((value) => value.toLowerCase().includes(term));
  }
  async function save(change: (current: ModelPreferences) => ModelPreferences) {
    issue.set("");
    const saved = await changeModelPreferences(id, change);
    if (!saved) issue.set("Couldn’t save model preferences. Try again.");
    return saved;
  }
  function toggle(list: string[], value: string) {
    return list.includes(value) ? list.filter((item) => item !== value) : [...list, value];
  }
  function move(model: string, offset: number) {
    const order = visible().map((row) => row.model_id);
    const index = order.indexOf(model);
    const other = order[index + offset];
    if (index < 0 || !other) return;
    order[index + offset] = model;
    order[index] = other;
    void save((current) => ({ ...current, order }));
  }
  async function add() {
    if (busy()) return;
    const model = modelId().trim();
    if (!model || new TextEncoder().encode(model).length > 256) {
      issue.set("Enter a model ID of up to 256 bytes.");
      return;
    }
    if (
      id === "pi" &&
      !/^[a-zA-Z0-9_.:][a-zA-Z0-9_.:-]*\/[a-zA-Z0-9_.:][a-zA-Z0-9_./:-]*$/.test(model)
    ) {
      issue.set("Enter a Pi model ID as provider/model.");
      return;
    }
    if (models().some((row) => row.model_id === model)) {
      issue.set("That model is already listed.");
      return;
    }
    if (await save((current) => ({ ...current, custom: [...current.custom, model] }))) {
      adding.set(false);
      modelId.set("");
      query.set("");
    }
  }
  function Row(row: { model: Model; hidden: boolean }) {
    const model = () => row.model.model_id;
    const label = () => row.model.name;
    const index = () => visible().findIndex((item) => item.model_id === model());
    const favorite = () => modelFavorite(id, model());
    return (
      <View class="min-h-8 min-w-0 flex-row items-center gap-2 rounded-md px-1 hover:bg-muted">
        <Button
          accessibilityLabel={(favorite() ? "Unfavorite " : "Favorite ") + label()}
          disabled={busy()}
          class="size-7 shrink-0 items-center justify-center rounded-sm focus-visible:ring-2 focus-visible:ring-ring"
          onPress={() => void save((p) => ({ ...p, favorites: toggle(p.favorites, model()) }))}
        >
          <Text class={favorite() ? "text-warning" : "text-muted-foreground"}>
            {favorite() ? "★" : "☆"}
          </Text>
        </Button>
        <View class="min-w-0 flex-1 flex-row flex-wrap items-baseline gap-x-2">
          <Text
            class={
              row.hidden
                ? "truncate text-xs text-muted-foreground"
                : "truncate text-xs text-foreground"
            }
          >
            {label()}
          </Text>
          <Text class="truncate font-mono text-[11px] text-muted-foreground">{model()}</Text>
        </View>
        <If when={row.model.custom}>
          <ActionButton
            label={"Remove " + label()}
            size="compact"
            variant="secondary"
            disabled={busy()}
            onPress={() =>
              void save((p) => ({
                ...p,
                custom: p.custom.filter((item) => item !== model()),
                hidden: p.hidden.filter((item) => item !== model()),
                order: p.order.filter((item) => item !== model()),
                favorites: p.favorites.filter((item) => item !== model()),
              }))
            }
          />
        </If>
        <If when={!row.hidden}>
          <Button
            accessibilityLabel={"Move " + label() + " up"}
            disabled={busy() || index() <= 0}
            class="size-6 items-center justify-center rounded-sm focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-40"
            onPress={() => move(model(), -1)}
          >
            <Text class="text-muted-foreground">↑</Text>
          </Button>
          <Button
            accessibilityLabel={"Move " + label() + " down"}
            disabled={busy() || index() >= visible().length - 1}
            class="size-6 items-center justify-center rounded-sm focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-40"
            onPress={() => move(model(), 1)}
          >
            <Text class="text-muted-foreground">↓</Text>
          </Button>
        </If>
        <Switch
          accessibilityLabel={"Show " + label() + " in picker"}
          checked={!row.hidden}
          disabled={busy()}
          class="h-7 w-8 shrink-0 justify-center rounded-sm focus-visible:ring-2 focus-visible:ring-ring"
          trackClass="h-[16px] w-8 justify-center rounded-full bg-muted px-[2px] checked:bg-primary"
          thumbClass="size-3 rounded-full bg-foreground checked:translate-x-[16px] checked:bg-primary-foreground motion-safe:transition-transform motion-safe:duration-[120ms]"
          onChange={() => void save((p) => ({ ...p, hidden: toggle(p.hidden, model()) }))}
        />
      </View>
    );
  }

  return (
    <View class="min-w-0 gap-2 border-t border-border pt-3">
      <Text class="text-sm font-semibold text-foreground">Models</Text>
      <If
        when={!!prefs()}
        else={
          <If
            when={loading()}
            else={
              <ActionButton
                label="Retry loading model preferences"
                variant="secondary"
                size="compact"
                onPress={refresh}
              />
            }
          >
            <Text class="text-xs text-muted-foreground">Loading model preferences…</Text>
          </If>
        }
      >
        <View class="flex-row flex-wrap items-center gap-2">
          <Input
            accessibilityLabel="Filter models"
            placeholder="Filter models"
            value={query()}
            onChange={({ value }) => query.set(value)}
            class={fieldClass + " w-60 max-w-full"}
          />
          <View class="flex-1" />
          <Text class="text-xs text-muted-foreground">
            {models().length + " models · " + hidden().length + " hidden"}
          </Text>
          <ActionButton
            label={visible().length ? "Disable all" : "Enable all"}
            size="compact"
            variant="secondary"
            disabled={busy() || !models().length}
            onPress={() =>
              void save((p) => ({
                ...p,
                hidden: visible().length ? models().map((model) => model.model_id) : [],
              }))
            }
          />
        </View>
        <If when={customSupported}>
          <If
            when={adding()}
            else={
              <View class="items-end">
                <ActionButton
                  label="Add custom model"
                  size="compact"
                  variant="secondary"
                  onPress={() => {
                    issue.set("");
                    adding.set(true);
                  }}
                />
              </View>
            }
          >
            <View class="min-w-0 flex-row flex-wrap items-center gap-2">
              <Input
                accessibilityLabel="Model ID"
                placeholder={id === "pi" ? "provider/model" : "Model ID"}
                value={modelId()}
                disabled={busy()}
                onChange={({ value }) => modelId.set(value)}
                onSubmit={() => void add()}
                class={fieldClass + " flex-1"}
              />
              <ActionButton
                label="Cancel"
                size="compact"
                variant="secondary"
                disabled={busy()}
                onPress={() => {
                  adding.set(false);
                  modelId.set("");
                  issue.set("");
                }}
              />
              <ActionButton
                label="Add"
                size="compact"
                disabled={busy()}
                onPress={() => void add()}
              />
            </View>
          </If>
        </If>
        <If when={issue()}>
          <Text class="text-xs text-destructive" accessibilityLiveRegion="polite">
            {issue()}
          </Text>
        </If>
        <Each of={visible().filter(matches)} key={(model) => model.model_id}>
          {(model) => <Row model={model()} hidden={false} />}
        </Each>
        <If when={hidden().some(matches)}>
          <Text class="pt-2 text-xs font-medium text-muted-foreground">Hidden from picker</Text>
          <Each of={hidden().filter(matches)} key={(model) => model.model_id}>
            {(model) => <Row model={model()} hidden />}
          </Each>
        </If>
        <If when={!models().some(matches)}>
          <Text class="text-xs text-muted-foreground">
            {query().trim() ? "No matching models." : "No models advertised."}
          </Text>
        </If>
      </If>
    </View>
  );
}
