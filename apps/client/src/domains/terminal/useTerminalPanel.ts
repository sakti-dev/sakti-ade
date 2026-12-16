import { cleanup, effect, keymap, signal, type ViewRef } from "nsh";
import type { TerminalRef } from "nsh/base";

export const terminalShortcut = "ctrl+`";
export const terminalMinimum = 120;
export const terminalMaximum = 440;

export function useTerminalPanel(settingsOpen: () => boolean, closePreview: () => boolean) {
  const visible = signal(false);
  const height = signal(220);
  let terminal: TerminalRef | undefined;
  let trigger: ViewRef | undefined;

  function toggle() {
    if (closePreview()) return;
    const open = !visible();
    visible.set(open);
    queueMicrotask(() => {
      if (visible() !== open || settingsOpen()) return;
      if (open) terminal?.focus();
      else trigger?.focus();
    });
  }

  keymap.bind(
    terminalShortcut,
    () => {
      if (!settingsOpen()) toggle();
    },
    { when: "always", overFocused: true },
  );
  effect(() => {
    if (!visible() || settingsOpen()) return;
    for (const [key, delta] of [
      ["alt+shift+up", 24],
      ["alt+shift+down", -24],
    ] as const) {
      cleanup(
        keymap.bind(
          key,
          () => {
            height.set(Math.max(terminalMinimum, Math.min(terminalMaximum, height() + delta)));
          },
          { when: "always", overFocused: true },
        ),
      );
    }
  });

  return {
    visible,
    height,
    toggle,
    setTrigger(ref: ViewRef) {
      trigger = ref;
    },
    setTerminal(ref: TerminalRef) {
      terminal = ref;
    },
  };
}
