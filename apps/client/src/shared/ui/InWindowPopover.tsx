import type { JSX } from "nsh";
import { computed, effect, Overlay, signal, View, windowSize, type ViewRef } from "nsh";
import { Button } from "nsh/base";

export function InWindowPopover(props: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  label: string;
  disabled?: boolean;
  triggerClass: string;
  trigger: JSX.Element;
  width: number;
  align?: "start" | "end";
  side?: "above" | "below";
  children: JSX.Element;
}) {
  let trigger: ViewRef | undefined;
  const opening = computed(() => (props.open ? {} : null));
  const anchor = signal<{ opening: object; x: number; y: number; width: number; height: number }>();
  const currentAnchor = () => {
    const frame = anchor();
    return frame?.opening === opening() ? frame : undefined;
  };
  const width = () => Math.min(props.width, windowSize().width - 24);

  async function reposition() {
    const current = opening();
    if (!current) return;
    const frame = await trigger?.measure();
    if (frame && opening() === current)
      anchor.set({ opening: current, ...frame.pagePosition, ...frame.bounds.size });
  }

  effect(() => {
    if (!opening()) return;
    windowSize();
    void reposition();
  });

  return (
    <>
      <Button
        ref={(node) => {
          trigger = node;
        }}
        onLayout={() => {
          if (props.open) void reposition();
        }}
        accessibilityLabel={props.label}
        disabled={props.disabled}
        accessibilityState={{ hasPopup: true }}
        expanded={props.open}
        onPress={() => props.onOpenChange(!props.open)}
        class={props.triggerClass}
      >
        {props.trigger}
      </Button>
      <If when={currentAnchor()}>
        {(frame) => (
          <Overlay
            style={{
              width: width(),
              left: Math.max(
                12,
                Math.min(
                  windowSize().width - width() - 12,
                  props.align === "start" ? frame().x : frame().x + frame().width - width(),
                ),
              ),
              ...(props.side === "below"
                ? { top: frame().y + frame().height + 6 }
                : { bottom: Math.max(12, windowSize().height - frame().y + 6) }),
            }}
            onCancel={() => {
              props.onOpenChange(false);
              queueMicrotask(() => trigger?.focus());
            }}
            onPressOutside={({ pagePosition: { x, y } }) => {
              const { x: left, y: top, width, height } = frame();
              if (x < left || x > left + width || y < top || y > top + height)
                props.onOpenChange(false);
            }}
          >
            <View class="overflow-hidden rounded-[10px] border border-input bg-popover">
              {props.children}
            </View>
          </Overlay>
        )}
      </If>
    </>
  );
}
