import { signal, Text, View, type JSX, type ViewRef } from "nsh";
import { Button, Collapsible } from "nsh/base";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";

export function ActivityDisclosure(props: {
  label: string;
  collapsedLabel?: string;
  trailing?: string;
  permission?: { label: string; icon: string; color: string };
  reveal?: boolean;
  onAnchor?: (node: ViewRef) => void;
  inline?: boolean;
  icon?: JSX.Element;
  marker?: string;
  markerClass?: string;
  failure?: "failed" | "interrupted";
  summary?: { timestamp?: string };
  children: JSX.Element;
}) {
  const toggled = signal<boolean | undefined>(undefined);
  const open = () => toggled() ?? props.reveal ?? false;
  const hovered = signal(false);
  const focused = signal(false);
  return (
    <Collapsible
      open={open()}
      content={
        <View class={props.inline ? "gap-1 pb-1" : "ml-3 gap-1 border-l border-border pb-1 pl-2"}>
          {props.children}
        </View>
      }
    >
      <Button
        ref={props.onAnchor}
        accessibilityLabel={props.label}
        accessibilityHint={
          props.permission?.label ??
          (props.failure === "failed"
            ? "Tool failed"
            : props.failure === "interrupted"
              ? "Tool interrupted"
              : undefined)
        }
        expanded={open()}
        class={
          props.summary
            ? "min-h-8 min-w-0 flex-row items-center gap-1.5 border-b border-border/40 px-1.5 focus-visible:ring-2 focus-visible:ring-ring"
            : "min-h-7 min-w-0 flex-row items-center gap-1.5 rounded-md px-1.5 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
        }
        onMouseEnter={() => {
          if (props.summary) hovered.set(true);
        }}
        onMouseLeave={() => hovered.set(false)}
        onFocusIn={() => focused.set(true)}
        onFocusOut={() => focused.set(false)}
        onPress={() => toggled.set(!open())}
      >
        {props.icon}
        <If when={props.marker}>
          <Text
            accessible={false}
            class={
              "w-4 shrink-0 text-center font-mono text-xs " +
              (props.markerClass ?? "text-muted-foreground")
            }
          >
            {props.marker}
          </Text>
        </If>
        <Text
          class={
            (props.summary
              ? "min-w-0 shrink truncate text-sm "
              : "min-w-0 flex-1 truncate text-xs ") +
            (props.failure ? "text-destructive" : "text-muted-foreground")
          }
        >
          {!open() && props.collapsedLabel ? props.collapsedLabel : props.label}
        </Text>
        <If when={props.permission}>
          {(permission) => (
            <Text class={"shrink-0 text-xs " + permission().color}>
              {permission().icon + " " + permission().label}
            </Text>
          )}
        </If>
        <If when={props.trailing}>
          <Text class="shrink-0 text-xs text-muted-foreground">{props.trailing}</Text>
        </If>
        <DisclosureChevron expanded={open()} vertical={!!props.summary} />
        <If when={props.summary && (hovered() || focused()) ? props.summary.timestamp : undefined}>
          {(timestamp) => (
            <>
              <View class="flex-1" />
              <Text class="shrink-0 text-xs text-muted-foreground">{timestamp()}</Text>
            </>
          )}
        </If>
      </Button>
    </Collapsible>
  );
}
