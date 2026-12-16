import { colorScheme, Image, keymap, Text, View } from "nsh";
import { Button, Terminal, Tooltip } from "nsh/base";
import theme from "~/theme.json";
import { useLocalShell } from "./useLocalShell";
import { terminalShortcut, type useTerminalPanel } from "./useTerminalPanel";

function terminalIcon(selected: boolean) {
  const colors = theme.cssVars[colorScheme()];
  const stroke = selected ? colors.primary : colors["muted-foreground"];
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 5h16v14H4zM8 9l3 3-3 3m5 0h3" fill="none" stroke="${stroke}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
  return "data:image/svg+xml," + encodeURIComponent(svg);
}

type Panel = ReturnType<typeof useTerminalPanel>;

export function TerminalToggle(props: { panel: Panel; open: boolean }) {
  const panel = props.panel;
  const label = () => (props.open ? "Hide terminal" : "Show terminal");
  return (
    <Button
      ref={panel.setTrigger}
      accessibilityLabel={label()}
      expanded={props.open}
      onPress={panel.toggle}
      class="size-8 shrink-0 items-center justify-center rounded-md hover:bg-muted aria-expanded:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
    >
      <Image
        testID="terminal-toggle-icon"
        src={terminalIcon(props.open)}
        fadeDuration={0}
        class="size-5"
      />
      <Tooltip placement="bottom">
        <Text class="rounded-md bg-popover px-2 py-1 text-xs text-foreground">
          {label() + " · " + keymap.label(terminalShortcut)}
        </Text>
      </Tooltip>
    </Button>
  );
}

export function TerminalPanel(props: { panel: Panel; fontFamily: string | null }) {
  const shell = useLocalShell(props.panel.visible);
  return (
    <View testID="terminal-panel" class="min-h-0 min-w-0 flex-1 bg-background">
      <View class="h-8 shrink-0 flex-row items-center gap-2 border-b border-workspace-outline bg-dock px-3">
        <Text class="shrink-0 text-xs font-semibold text-foreground">Terminal</Text>
        <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">Local shell</Text>
        <If when={shell.status() === "exited" || shell.status() === "error"}>
          <Text class="shrink-0 text-xs text-muted-foreground">
            {shell.status() === "exited" ? "Shell exited" : "Shell unavailable"}
          </Text>
          <Button
            onPress={shell.restart}
            class="h-6 shrink-0 justify-center rounded-md px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
          >
            <Text class="text-xs text-foreground">New shell</Text>
          </Button>
        </If>
        <Button
          accessibilityLabel="Hide terminal panel"
          onPress={props.panel.toggle}
          class="size-6 shrink-0 items-center justify-center rounded-md hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
        >
          <Text class="text-sm leading-none text-muted-foreground">×</Text>
        </Button>
      </View>
      <If when={shell.notice()}>
        <Text class="px-3 py-1 text-xs text-warning" accessibilityLiveRegion="polite">
          {shell.notice()}
        </Text>
      </If>
      <Terminal
        fontFamily={props.fontFamily}
        ref={(node) => {
          shell.setTerminal(node);
          props.panel.setTerminal(node);
        }}
        accessibilityLabel="Local terminal"
        accessibilityDescription="Use Alt+Shift+Up or Down to resize the panel."
        onResize={shell.resize}
        onData={shell.input}
        cursorClass="bg-foreground/60"
        class="min-h-0 min-w-0 flex-1 px-3 py-2 focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring"
      />
    </View>
  );
}
