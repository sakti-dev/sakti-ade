import { colorScheme, Image, Text, View, type ViewRef } from "nsh";
import { Button, Tooltip } from "nsh/base";
import theme from "~/theme.json";
import type { WorkspaceSection } from "./useWorkspaceNavigation";
import { railInset, railWidth } from "./workspace-layout";

const glyphs = {
  Inbox: "M5 4h14l3 9v6a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1v-6zm-3 9h6l2 3h4l2-3h6",
  Files: "M3 6a1 1 0 0 1 1-1h5l2 2h9a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1Z",
  Git: "M6 4v12M6 15c0-5 12-1 12-8M9 18a3 3 0 1 1-6 0 3 3 0 1 1 6 0ZM21 5a3 3 0 1 1-6 0 3 3 0 1 1 6 0Z",
  Context: "M3 8l9-5 9 5-9 5ZM3 12l9 5 9-5M3 16l9 5 9-5",
  Scripts: "m5 6 6 6-6 6M13 18h6",
  "First run": "M12 3 4 7v10l8 4 8-4V7ZM12 8v8M8 12h8",
  Settings:
    "M9.5 3h5l.7 2 2 .9 2.1-.6 2.4 4.1-1.5 1.6v2l1.5 1.6-2.4 4.1-2.1-.6-2 .9-.7 2h-5l-.7-2-2-.9-2.1.6-2.4-4.1L3.8 13v-2L2.3 9.4l2.4-4.1 2.1.6 2-.9ZM15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0Z",
};

type Destination = keyof typeof glyphs;

function iconSource(destination: Destination, selected: boolean) {
  const colors = theme.cssVars[colorScheme()];
  const stroke = selected ? colors["primary-foreground"] : colors["muted-foreground"];
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="${stroke}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="${glyphs[destination]}"/></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

function RailButton(props: {
  label: Destination;
  size?: number;
  selected?: boolean;
  onPress?: () => void;
  buttonRef?: (node: ViewRef) => void;
}) {
  const label = () => (props.onPress ? props.label : `${props.label} · Not available yet`);
  return (
    <Button
      ref={props.buttonRef}
      accessibilityLabel={label()}
      selected={props.selected}
      disabled={!props.onPress}
      class={
        "size-8 shrink-0 items-center justify-center rounded-[10px] focus-visible:ring-2 focus-visible:ring-ring " +
        "disabled:opacity-[.54] motion-safe:transition-colors motion-safe:duration-[120ms] " +
        (props.selected ? "bg-primary" : "hover:bg-muted")
      }
      onPress={props.onPress}
    >
      <Image
        src={iconSource(props.label, props.selected ?? false)}
        fadeDuration={0}
        style={{ width: props.size ?? 19, height: props.size ?? 19 }}
      />
      <Tooltip placement="right">
        <Text class="rounded-md bg-popover px-2 py-1 text-xs text-foreground">{label()}</Text>
      </Tooltip>
    </Button>
  );
}

export function WorkspaceRail(props: {
  section?: WorkspaceSection;
  onInbox: () => void;
  onFiles?: () => void;
  onGit?: () => void;
  onContext?: () => void;
  onScripts?: () => void;
  onSettings?: () => void;
  settingsRef?: (node: ViewRef) => void;
}) {
  return (
    <View
      class="mb-[7px] min-h-0 shrink-0 items-center justify-between rounded-[22px] border border-workspace-outline bg-dock py-[11px]"
      style={{ width: railWidth, marginLeft: railInset, marginRight: railInset }}
    >
      <View class="items-center gap-1">
        <RailButton
          label="Inbox"
          selected={props.section === undefined || props.section === "inbox"}
          onPress={props.onInbox}
        />
        <RailButton label="Files" selected={props.section === "files"} onPress={props.onFiles} />
        <RailButton label="Git" selected={props.section === "git"} onPress={props.onGit} />
        <RailButton
          label="Context"
          selected={props.section === "context"}
          onPress={props.onContext}
        />
        <RailButton
          label="Scripts"
          selected={props.section === "scripts"}
          onPress={props.onScripts}
        />
      </View>
      <View class="items-center gap-1">
        <RailButton label="First run" size={17} />
        <RailButton
          label="Settings"
          size={18}
          onPress={props.onSettings}
          buttonRef={props.settingsRef}
        />
      </View>
    </View>
  );
}
