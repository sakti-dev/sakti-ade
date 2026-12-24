import { Text, View, type JSX } from "nsh";

export function TransitionCard(props: {
  title: string;
  eyebrow?: string;
  marker?: string;
  icon?: JSX.Element;
  meta?: string;
  description?: string;
  headerAction?: JSX.Element;
  children?: JSX.Element;
  actions?: JSX.Element;
}) {
  return (
    <View class="my-1 min-w-0 overflow-hidden rounded-xl border border-border bg-card">
      <View class="min-w-0 flex-row items-center gap-2 border-b border-border px-3 py-2">
        <View class="size-7 shrink-0 items-center justify-center rounded-lg bg-secondary">
          {props.icon ?? (
            <Text accessible={false} class="text-sm text-primary">
              {props.marker ?? "◇"}
            </Text>
          )}
        </View>
        <View class="min-w-0 flex-1 flex-row flex-wrap items-baseline gap-x-2">
          <Text class="text-sm font-semibold text-foreground">{props.title}</Text>
          <If when={props.eyebrow}>
            <Text class="text-xs text-muted-foreground">{props.eyebrow}</Text>
          </If>
        </View>
        <If when={props.meta}>
          <Text class="text-xs text-muted-foreground">{props.meta}</Text>
        </If>
        {props.headerAction}
      </View>
      <If when={props.description || props.children}>
        <View class="gap-2 px-3 py-2">
          <If when={props.description}>
            <Text class="text-sm text-foreground">{props.description}</Text>
          </If>
          {props.children}
        </View>
      </If>
      <If when={props.actions}>
        <View class="flex-row flex-wrap items-center justify-end gap-2 border-t border-border px-3 py-2">
          {props.actions}
        </View>
      </If>
    </View>
  );
}
