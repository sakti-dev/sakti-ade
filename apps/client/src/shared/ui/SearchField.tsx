import { colorScheme, Image, signal, View, type ViewRef } from "nsh";
import { Input } from "nsh/base";
import theme from "~/theme.json";

function searchIcon() {
  const stroke = theme.cssVars[colorScheme()]["muted-foreground"];
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="${stroke}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M17 10.5a6.5 6.5 0 1 1-13 0 6.5 6.5 0 0 1 13 0Zm-2 5 5 5"/></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

export function SearchField(props: {
  label: string;
  value: string;
  onChange: (value: string) => void;
  inputRef?: (node: ViewRef) => void;
}) {
  const focused = signal(false);
  let input: ViewRef | undefined;
  return (
    <View
      class={
        "h-[30px] shrink-0 flex-row items-center gap-[7px] rounded-[6px] bg-search-surface px-2 " +
        (focused() ? "ring-2 ring-inset ring-primary" : "")
      }
    >
      <View focusable={false} onPress={() => input?.focus()}>
        <Image src={searchIcon()} fadeDuration={0} class="size-3.5 shrink-0" />
      </View>
      <Input
        ref={(node) => {
          input = node;
          props.inputRef?.(node);
        }}
        accessibilityLabel={props.label}
        placeholder={props.label + "…"}
        value={props.value}
        onChange={({ value }) => props.onChange(value)}
        onFocus={() => focused.set(true)}
        onBlur={() => focused.set(false)}
        class="h-[30px] min-w-0 flex-1 bg-transparent p-0 text-xs text-foreground placeholder:text-muted-foreground"
      />
    </View>
  );
}
