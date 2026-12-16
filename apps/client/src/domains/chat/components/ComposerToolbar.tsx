import { colorScheme, Image, signal, Text, View, windowSize, type JSX } from "nsh";
import { Button } from "nsh/base";
import theme from "~/theme.json";
import { InWindowPopover } from "~/shared/ui/InWindowPopover";

const glyphs = {
  clip: "M20 11.5l-7.8 7.8a4.4 4.4 0 0 1-6.2-6.2l8.3-8.3a2.8 2.8 0 0 1 4 4l-8.1 8.1a1.2 1.2 0 0 1-1.7-1.7l7.4-7.4",
  shield: "m12 3 7 3v5c0 4-3.5 7.5-7 10-3.5-2.5-7-6-7-10V6l7-3Zm0 5v4m0 3h.01",
  hand: "M7 11V6a1.5 1.5 0 0 1 3 0v4-6a1.5 1.5 0 0 1 3 0v6-5a1.5 1.5 0 0 1 3 0v6-3a1.5 1.5 0 1 1 3 0v5a7 7 0 0 1-14 1l-1-2a1.5 1.5 0 0 1 3-1Z",
  edit: "M11 20H5V4h10l3 3v3m-5 8 6-6 2 2-6 6h-2z",
  mic: "M12 3a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0V6a3 3 0 0 1 3-3ZM6 10v1a6 6 0 0 0 12 0v-1m-6 7v4m-3 0h6",
  send: "M12 19V5M5 12l7-7 7 7",
};

type IconName = keyof typeof glyphs;

function ComposerIcon(props: { name: IconName; emphasized?: boolean; size?: number }) {
  const source = () => {
    const colors = theme.cssVars[colorScheme()];
    const stroke = props.emphasized ? colors["primary-foreground"] : colors["muted-foreground"];
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="${glyphs[props.name]}" fill="none" stroke="${stroke}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
    return "data:image/svg+xml," + encodeURIComponent(svg);
  };
  return (
    <Image
      src={source()}
      fadeDuration={0}
      style={{ width: props.size ?? 16, height: props.size ?? 16 }}
    />
  );
}

const iconButton =
  "size-[29px] shrink-0 items-center justify-center rounded-md hover:bg-muted aria-expanded:bg-muted focus-visible:ring-2 focus-visible:ring-ring";
const permissions = [
  { label: "Ask for approval", icon: "hand" },
  { label: "Accept edits", icon: "edit" },
  { label: "Full access", icon: "shield" },
] as const;

function PermissionsMenu() {
  const open = signal(false);
  return (
    <InWindowPopover
      width={206}
      align="start"
      label="Permissions"
      open={open()}
      onOpenChange={open.set}
      triggerClass={iconButton}
      trigger={<ComposerIcon name="shield" />}
    >
      <View class="p-[5px]">
        <Each of={permissions} key={(mode) => mode.label}>
          {(mode) => (
            <Button
              disabled
              accessibilityLabel={mode().label}
              class="min-h-7 flex-row items-center gap-[7px] rounded-md px-[7px] py-1"
            >
              <ComposerIcon name={mode().icon} size={14} />
              <Text class="text-xs text-muted-foreground">{mode().label}</Text>
            </Button>
          )}
        </Each>
        <Text class="px-[7px] py-1 text-xs text-muted-foreground">
          Captain permissions are set by the Host.
        </Text>
      </View>
    </InWindowPopover>
  );
}

export function ComposerToolbar(props: {
  canSend: boolean;
  onSend: () => void;
  modelPicker: JSX.Element;
  projectScope?: JSX.Element;
  sendLabel?: string;
  showTools?: boolean;
}) {
  const wide = () => windowSize().width >= 560;
  const showTools = () => props.showTools !== false && wide();
  return (
    <View class="min-w-0 flex-row items-center justify-between gap-[5px]">
      <View class="min-w-0 flex-1 flex-row items-center gap-[5px]">
        <If when={showTools()}>
          <Button accessibilityLabel="Attach a file" disabled class={iconButton}>
            <ComposerIcon name="clip" />
          </Button>
          <PermissionsMenu />
        </If>
        {props.projectScope}
      </View>
      <View class="shrink-0 flex-row items-center gap-[5px]">
        <If when={wide() || props.showTools === false}>{props.modelPicker}</If>
        <If when={showTools()}>
          <Button accessibilityLabel="Voice input" disabled class={iconButton}>
            <ComposerIcon name="mic" size={15} />
          </Button>
        </If>
        <Button
          testID="composer-send"
          accessibilityLabel={props.sendLabel ?? "Send"}
          disabled={!props.canSend}
          class="size-8 shrink-0 items-center justify-center rounded-full bg-primary hover:bg-primary/90 active:bg-primary/75 disabled:bg-input focus-visible:ring-2 focus-visible:ring-ring motion-safe:transition-colors motion-safe:duration-150"
          onPress={props.onSend}
        >
          <ComposerIcon name="send" emphasized={props.canSend} />
        </Button>
      </View>
    </View>
  );
}
