import { colorScheme, Image, Text, View, windowSize, type JSX } from "nsh";
import theme from "~/theme.json";

function markSource() {
  const colors = theme.cssVars[colorScheme()];
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 28 28"><path fill="${colors.primary}" d="M14 1 18.6 9.4 27 14 18.6 18.6 14 27 9.4 18.6 1 14 9.4 9.4Z"/><path fill="${colors.sidebar}" d="M14 8.2 16 12 19.8 14 16 16 14 19.8 12 16 8.2 14 12 12Z"/></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

export function WorkspaceHeader(props: { children?: JSX.Element; subtitle?: string }) {
  return (
    <View
      testID="workspace-header"
      class="shrink-0 flex-row items-center justify-between bg-sidebar pr-3"
      style={{ height: windowSize().height <= 830 ? 45 : 49 }}
    >
      <View class="flex-row items-center">
        <View class="w-14 shrink-0 items-center">
          <Image src={markSource()} fadeDuration={0} class="size-5" />
        </View>
        <Text
          class="text-foreground"
          style={{ fontSize: 15, fontWeight: 660, letterSpacing: -0.45 }}
        >
          Sakti
        </Text>
        <If when={props.subtitle}>
          <Text class="ml-3 text-sm text-muted-foreground">{props.subtitle}</Text>
        </If>
      </View>
      {props.children}
    </View>
  );
}
