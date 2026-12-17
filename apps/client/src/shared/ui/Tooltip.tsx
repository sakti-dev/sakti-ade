import {
  cleanup,
  inputModality,
  Overlay,
  signal,
  Text,
  View,
  windowSize,
  type JSX,
  type ViewRef,
} from "nsh";

const gap = 4;
const inset = 6;
const hoverDelayMs = 500;

export function Tooltip(props: {
  placement: "bottom" | "right";
  label: string;
  children: JSX.Element;
}) {
  let anchor: ViewRef | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let generation = 0;
  const frame = signal<{ x: number; y: number; width: number; height: number }>();
  const size = signal<{ width: number; height: number }>();

  function close() {
    clearTimeout(timer);
    generation++;
    if (frame()) frame.set(undefined);
    if (size()) size.set(undefined);
  }

  function open(delay: number) {
    close();
    const request = generation;
    timer = setTimeout(async () => {
      const measured = await anchor?.measure();
      if (request === generation && measured) {
        frame.set({ ...measured.pagePosition, ...measured.bounds.size });
      }
    }, delay);
  }

  cleanup(() => {
    clearTimeout(timer);
    generation++;
  });

  function position(trigger: NonNullable<ReturnType<typeof frame>>) {
    const window = windowSize();
    const popup = size() ?? { width: 0, height: 0 };
    const right = props.placement === "right";
    const x = right
      ? trigger.x + trigger.width + gap + popup.width <= window.width - inset
        ? trigger.x + trigger.width + gap
        : trigger.x - gap - popup.width
      : trigger.x + (trigger.width - popup.width) / 2;
    const y = right
      ? trigger.y + (trigger.height - popup.height) / 2
      : trigger.y + trigger.height + gap + popup.height <= window.height - inset
        ? trigger.y + trigger.height + gap
        : trigger.y - gap - popup.height;
    return {
      left: Math.max(inset, Math.min(x, window.width - inset - popup.width)),
      top: Math.max(inset, Math.min(y, window.height - inset - popup.height)),
      maxWidth: Math.max(0, window.width - 2 * inset),
      pointerEvents: "none" as const,
      opacity: size() ? 1 : 0,
    };
  }

  return (
    <>
      <View
        ref={(node) => {
          anchor = node;
        }}
        class="min-w-0 shrink-0"
        onMouseEnter={() => open(hoverDelayMs)}
        onMouseLeave={close}
        onMouseUp={close}
        onFocusIn={() => {
          if (inputModality() === "keyboard") open(0);
        }}
        onFocusOut={close}
      >
        {props.children}
      </View>
      <If when={frame()}>
        {(trigger) => (
          <Overlay style={position(trigger())}>
            <View
              testID="app-tooltip"
              class="min-w-0 rounded-md bg-popover px-2 py-1"
              onLayout={({ bounds }) => {
                const next = bounds.size;
                const current = size();
                if (current?.width !== next.width || current.height !== next.height) size.set(next);
              }}
            >
              <Text class="truncate text-xs text-foreground">{props.label}</Text>
            </View>
          </Overlay>
        )}
      </If>
    </>
  );
}
