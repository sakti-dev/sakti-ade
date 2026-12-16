import { colorScheme, Image } from "nsh";
import { Button } from "nsh/base";
import theme from "~/theme.json";

function iconSource(expanded: boolean) {
  const stroke = theme.cssVars[colorScheme()]["muted-foreground"];
  const divider = expanded ? "M9 4v16" : "m10 9 3 3-3 3";
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="${stroke}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="16" rx="2"/><path d="${divider}"/></svg>`;
  return "data:image/svg+xml," + encodeURIComponent(svg);
}

export function SidebarToggle(props: { expanded: boolean; onPress: () => void }) {
  return (
    <Button
      testID="workspace-sidebar-toggle"
      accessibilityLabel={props.expanded ? "Hide sidebar" : "Show sidebar"}
      expanded={props.expanded}
      class="size-8 shrink-0 items-center justify-center rounded-md hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
      onPress={props.onPress}
    >
      <Image src={iconSource(props.expanded)} fadeDuration={0} class="size-5" />
    </Button>
  );
}
