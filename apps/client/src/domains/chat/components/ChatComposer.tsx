import type { PermissionControl } from "~/contracts/permission-mode";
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
  onStop?: () => void;
  canStop?: boolean;
  onChange: (value: string) => void;
  onSend: () => void;
}) {
  const fieldHeight = signal(53);
  const focused = signal(false);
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
          onChange={({ value }) => props.onChange(value)}
          onSubmit={props.onSend}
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
      <ComposerToolbar
        action={props.action ?? "send"}
        canSend={props.canSend}
        canStop={props.canStop}
        onStop={props.onStop}
        onSend={props.onSend}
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
    </View>
  );
}
