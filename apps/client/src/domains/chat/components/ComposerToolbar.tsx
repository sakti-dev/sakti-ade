import { colorScheme, Image, signal, Text, View, windowSize, type JSX } from "nsh";
import { Button } from "nsh/base";
import type { PermissionControl } from "~/domains/chat/permission-control";
import { permissionLabel } from "~/domains/chat/permission-control";
import theme from "~/theme.json";
import { Tooltip } from "~/shared/ui/Tooltip";
import { InWindowPopover } from "~/shared/ui/InWindowPopover";

const glyphs = {
  check: "M5 12l4 4L19 6",
  clip: "M20 11.5l-7.8 7.8a4.4 4.4 0 0 1-6.2-6.2l8.3-8.3a2.8 2.8 0 0 1 4 4l-8.1 8.1a1.2 1.2 0 0 1-1.7-1.7l7.4-7.4",
  shield: "m12 3 7 3v5c0 4-3.5 7.5-7 10-3.5-2.5-7-6-7-10V6l7-3Zm0 5v4m0 3h.01",
  hand: "M7 11V6a1.5 1.5 0 0 1 3 0v4-6a1.5 1.5 0 0 1 3 0v6-5a1.5 1.5 0 0 1 3 0v6-3a1.5 1.5 0 1 1 3 0v5a7 7 0 0 1-14 1l-1-2a1.5 1.5 0 0 1 3-1Z",
  edit: "M11 20H5V4h10l3 3v3m-5 8 6-6 2 2-6 6h-2z",
  mic: "M12 3a3 3 0 0 1 3 3v5a3 3 0 0 1-6 0V6a3 3 0 0 1 3-3ZM6 10v1a6 6 0 0 0 12 0v-1m-6 7v4m-3 0h6",
  send: "M12 19V5M5 12l7-7 7 7",
  steer: "M19 19v-6a5 5 0 0 0-5-5H5m5-5L5 8l5 5",
  stop: "M7 7h10v10H7z",
  pending: "M12 7v5l2 1M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18Z",
};

type IconName = keyof typeof glyphs;

function ComposerIcon(props: { name: IconName; emphasized?: boolean; size?: number }) {
  const source = () => {
    const colors = theme.cssVars[colorScheme()];
    const stroke =
      props.name === "check"
        ? colors.primary
        : props.emphasized
          ? colors[props.name === "stop" ? "foreground" : "primary-foreground"]
          : colors["muted-foreground"];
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
  { mode: "ask_for_approval", label: "Ask for approval", icon: "hand" },
  { mode: "accept_edits", label: "Accept edits", icon: "edit" },
  { mode: "full_access", label: "Full access", icon: "shield" },
] as const;

function PermissionsMenu(props: { permission?: PermissionControl }) {
  const open = signal(false);
  const selectedMode = () => permissions.find(({ mode }) => mode === props.permission?.mode);
  return (
    <InWindowPopover
      width={206}
      align="start"
      label="Permissions"
      open={open()}
      onOpenChange={open.set}
      triggerClass={iconButton}
      trigger={<ComposerIcon name={selectedMode()?.icon ?? "shield"} />}
    >
      <View class="gap-0.5 p-[5px]">
        <Each of={permissions} key={(mode) => mode.label}>
          {(mode) => {
            const selected = () => props.permission?.mode === mode().mode;
            const active = () => selected() && !props.permission?.pendingMode;
            return (
              <Button
                disabled={!props.permission?.onChange}
                selected={selected()}
                accessibilityLabel={mode().label}
                class={
                  "min-h-7 flex-row items-center gap-[7px] rounded-md px-[7px] py-1 " +
                  (selected() ? "bg-accent" : "hover:bg-muted")
                }
                onPress={() => {
                  if (!props.permission?.onChange) return;
                  if (!active()) props.permission.onChange(mode().mode);
                  open.set(false);
                }}
              >
                <ComposerIcon name={mode().icon} size={14} />
                <Text
                  class={
                    selected()
                      ? "grow text-xs font-semibold text-foreground"
                      : "grow text-xs text-muted-foreground"
                  }
                >
                  {mode().label}
                </Text>
                <If when={selected()}>
                  <ComposerIcon name="check" size={14} />
                </If>
              </Button>
            );
          }}
        </Each>
        <If when={props.permission?.pendingMode}>
          {(mode) => (
            <View
              testID="permission-pending"
              class="min-h-7 flex-row items-center gap-[7px] rounded-md px-[7px] py-1"
            >
              <ComposerIcon name="pending" size={14} />
              <Text class="grow text-xs text-muted-foreground" accessibilityLiveRegion="polite">
                {"Pending · " + permissionLabel[mode()]}
              </Text>
            </View>
          )}
        </If>
      </View>
    </InWindowPopover>
  );
}

export function ComposerToolbar(props: {
  action: "send" | "steer" | "stop";
  agentName?: string;
  canSend: boolean;
  canStop?: boolean;
  onStop?: () => void;
  onSend: () => void;
  modelPicker: JSX.Element;
  projectScope?: JSX.Element;
  permission?: PermissionControl;
  contextUsage?: JSX.Element;
}) {
  const wide = () => windowSize().width >= 560;
  const enabled = () => (props.action === "stop" ? !!props.canStop : props.canSend);
  const label = () =>
    props.action === "send"
      ? "Send"
      : (props.action === "stop" ? "Stop " : "Steer ") + (props.agentName ?? "agent");
  const steerHint = "Queues your message for the next turn.";
  const press = () => {
    if (!enabled()) return;
    if (props.action === "stop") props.onStop?.();
    else props.onSend();
  };
  return (
    <View class="min-w-0 flex-row flex-wrap items-center justify-between gap-[5px]">
      <View class="min-w-0 grow flex-row items-center gap-[5px]">
        <If when={wide()}>
          <Button accessibilityLabel="Attach a file" disabled class={iconButton}>
            <ComposerIcon name="clip" />
          </Button>
          <PermissionsMenu permission={props.permission} />
        </If>
        {props.projectScope}
      </View>
      <View class="ml-auto shrink-0 flex-row items-center gap-[5px]">
        <If when={wide()}>{props.modelPicker}</If>
        {props.contextUsage}
        <If when={wide()}>
          <Button accessibilityLabel="Voice input" disabled class={iconButton}>
            <ComposerIcon name="mic" size={15} />
          </Button>
        </If>
        <Tooltip
          placement="right"
          label={props.action === "steer" ? label() + " · " + steerHint : label()}
        >
          <Button
            testID="composer-send"
            accessibilityLabel={label()}
            accessibilityHint={props.action === "steer" ? steerHint : undefined}
            disabled={!enabled()}
            class={
              "size-8 shrink-0 items-center justify-center rounded-full disabled:bg-input focus-visible:ring-2 focus-visible:ring-ring motion-safe:transition-colors motion-safe:duration-150 " +
              (props.action === "stop"
                ? "bg-muted hover:bg-accent active:bg-input"
                : "bg-primary hover:bg-primary/90 active:bg-primary/75")
            }
            onPress={press}
          >
            <ComposerIcon name={props.action} emphasized={enabled()} />
          </Button>
        </Tooltip>
      </View>
    </View>
  );
}
