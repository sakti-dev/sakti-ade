import { colorScheme, Image, keymap, Text } from "nsh";
import { Button } from "nsh/base";
import theme from "~/theme.json";

const shortcut = "alt+1";
const compass = "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM16 8l-2.5 5.5L8 16l2.5-5.5L16 8Z";

function compassSource() {
  const stroke = theme.cssVars[colorScheme()].primary;
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="${stroke}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="${compass}"/></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

export function CaptainButton(props: { selected: boolean; onPress: () => void }) {
  return (
    <Button
      testID="captain-entry"
      accessibilityLabel="Captain"
      selected={props.selected}
      class={
        "min-h-12 flex-row items-center gap-2.5 rounded-lg border px-3 py-2.5 " +
        "focus-visible:ring-2 focus-visible:ring-ring motion-safe:transition-colors motion-safe:duration-[120ms] " +
        (props.selected
          ? "border-primary bg-captain-selected"
          : "border-captain-border hover:bg-muted")
      }
      onPress={props.onPress}
    >
      <Image src={compassSource()} fadeDuration={0} class="size-[18px] shrink-0" />
      <Text class="min-w-0 flex-1 text-sm text-foreground" style={{ fontWeight: 620 }}>
        Captain
      </Text>
      <Text class="shrink-0 px-[5px] py-px text-[11px] text-muted-foreground">
        {keymap.label(shortcut)}
      </Text>
    </Button>
  );
}
