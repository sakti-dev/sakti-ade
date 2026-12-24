import type { PermissionControl } from "~/domains/chat/permission-control";
import { permissionLabel } from "~/domains/chat/permission-control";
import { cleanup, colorScheme, effect, signal, Text, untracked, View, type JSX } from "nsh";
import { Input } from "nsh/base";
import theme from "~/theme.json";
import { ComposerModelPicker } from "~/domains/agents/ComposerModelPicker";
import type { useModelPicker } from "~/domains/agents/useModelPicker";
import type { AgentSelection } from "~/contracts/agent-selection";
import { ComposerToolbar } from "./ComposerToolbar";

export function ChatComposer(props: {
  inputId: string;
  label: string;
  value: string;
  canSend: boolean;
  picker?: ReturnType<typeof useModelPicker>;
  defaultSelection?: AgentSelection | null;
  projectScope?: JSX.Element;
  permission?: PermissionControl;
  contextUsage?: JSX.Element;
  disabled?: boolean;
  action?: "send" | "steer" | "stop";
  agentName?: string;
  streaming?: boolean;
  approvalPending?: boolean;
  canQueue?: boolean;
  onStop?: () => void;
  canStop?: boolean;
  onChange: (value: string) => void;
  onSend: () => void;
}) {
  const fieldHeight = signal(53);
  const focused = signal(false);
  const queued = signal<string | null>(null);
  let stopRequested = false;
  const action = () =>
    props.action ??
    (props.streaming
      ? props.value.trim() && queued() !== props.value
        ? "steer"
        : "stop"
      : "send");
  const canSubmit = () =>
    (props.action === undefined && props.streaming ? !!props.canQueue : props.canSend) &&
    !props.permission?.pendingMode;
  function submit() {
    if (action() === "stop" || !canSubmit()) return;
    if (props.action === undefined && props.streaming) {
      stopRequested = false;
      queued.set(props.value);
    } else props.onSend();
  }
  effect(() => {
    const message = queued();
    if (message === null) return;
    if (props.streaming) {
      if (props.approvalPending && props.canStop && !stopRequested) {
        const timer = setTimeout(() => {
          if (queued() !== message || !props.approvalPending || !props.canStop) return;
          stopRequested = true;
          props.onStop?.();
        }, 0);
        cleanup(() => clearTimeout(timer));
      }
      return;
    }
    if (!props.canSend) return;
    const timer = setTimeout(() => {
      if (queued() !== message || props.streaming || !props.canSend) return;
      queued.set(null);
      if (props.value === message) props.onSend();
    }, 0);
    cleanup(() => clearTimeout(timer));
  });
  const colors = () => theme.cssVars[colorScheme()];
  let requestedCatalog = false;
  effect(() => {
    const picker = props.picker;
    if (props.defaultSelection && picker && !requestedCatalog) {
      requestedCatalog = true;
      untracked(() => void picker.load());
    }
  });
  effect(() => {
    const inputId = props.inputId;
    let dispose: (() => void) | undefined;
    let disposed = false;
    cleanup(() => {
      disposed = true;
      dispose?.();
    });
    void import("sakti-composer")
      .then(({ ComposerAppearance }) => {
        if (disposed) return;
        ComposerAppearance.integrateSurface(
          inputId,
          theme.cssVars.light.foreground,
          theme.cssVars.dark.foreground,
        );
        dispose = () => ComposerAppearance.removeSurface(inputId);
      })
      .catch(() => {});
  });

  return (
    <View
      class={
        "gap-[6px] rounded-2xl border bg-composer px-[9px] pb-2 pt-3 " +
        (focused() ? "border-input" : "border-border")
      }
    >
      <View class="relative min-w-0">
        <Input
          testID={props.inputId}
          accessibilityLabel={props.label}
          disabled={props.disabled}
          multiline
          returnKeyType="send"
          submitBehavior="submit"
          value={props.value}
          style={{
            height: fieldHeight(),
            backgroundColor: colors().composer,
            selectionColor: colors().primary,
          }}
          class="w-full px-[6px] py-0 text-sm leading-5 text-foreground"
          onFocus={() => focused.set(true)}
          onBlur={() => focused.set(false)}
          onContentSizeChange={({ size }) =>
            fieldHeight.set(Math.min(116, Math.max(53, size.height)))
          }
          onChange={({ value }) => {
            if (queued() !== null && queued() !== value) queued.set(null);
            props.onChange(value);
          }}
          onSubmit={submit}
        />
        <If when={!props.value}>
          <Text
            accessible={false}
            class="pointer-events-none absolute inset-x-[6px] top-0 text-sm leading-5 text-muted-foreground"
          >
            Ask anything. @ files, $ skills, / commands
          </Text>
        </If>
      </View>
      <If when={queued() !== null}>
        <Text class="px-[6px] text-xs text-muted-foreground" accessibilityLiveRegion="polite">
          Follow-up queued
        </Text>
      </If>
      <ComposerToolbar
        action={action()}
        agentName={props.agentName}
        canSend={canSubmit()}
        canStop={props.canStop}
        onStop={props.onStop}
        onSend={submit}
        modelPicker={
          <If when={props.picker}>
            {(picker) => (
              <ComposerModelPicker
                picker={picker()}
                disabled={props.disabled}
                defaultSelection={props.defaultSelection}
              />
            )}
          </If>
        }
        permission={props.permission}
        projectScope={props.projectScope}
        contextUsage={props.contextUsage}
      />
      <If when={props.permission?.issue}>
        <Text
          testID="permission-issue"
          class="px-[6px] pt-1 text-xs text-destructive"
          accessibilityLiveRegion="polite"
        >
          {props.permission?.issue}
        </Text>
      </If>
      <If when={props.permission?.issue ? undefined : props.permission?.pendingMode}>
        {(mode) => (
          <Text
            class="px-[6px] pt-1 text-xs text-muted-foreground"
            accessibilityLiveRegion="polite"
          >
            {"Applying " + permissionLabel[mode()] + "…"}
          </Text>
        )}
      </If>
    </View>
  );
}
