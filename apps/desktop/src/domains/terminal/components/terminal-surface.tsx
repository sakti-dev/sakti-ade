import { createEffect, onCleanup } from "solid-js";

import type { GhosttyTheme } from "../ghostty/core";
import { GhosttyTerminalSurface } from "../ghostty/surface";
import {
  scrollbackForTerminal,
  sendTerminalInput,
  sendTerminalResize,
  subscribeTerminalOutput,
} from "../stores/terminal-store";

const SAKTI_TERMINAL_THEME: GhosttyTheme = {
  background: { b: 0, g: 0, r: 0 },
  cursor: { b: 245, g: 245, r: 245 },
  foreground: { b: 245, g: 245, r: 245 },
  selectionBackground: "rgba(37, 99, 235, 0.35)",
};

export interface TerminalSurfaceProps {
  readonly terminalId: string;
  readonly visible: boolean;
  readonly onSurfaceError?: (message: string) => void;
}

/**
 * SolidJS mount wrapper for `GhosttyTerminalSurface`.
 * Output streaming bypasses reactive signals and writes directly to Ghostty.
 */
export const TerminalSurface = (props: TerminalSurfaceProps) => {
  let mountEl: HTMLDivElement | undefined;
  let surface: GhosttyTerminalSurface | null = null;
  let disposed = false;

  createEffect(
    () => props.terminalId,
    (terminalId) => {
      const target = mountEl;
      if (!target) {
        return;
      }

      surface = null;
      disposed = false;
      const bufferedChunks: string[] = [];
      const unsubscribeOutput = subscribeTerminalOutput(terminalId, (chunk) => {
        if (surface) {
          surface.write(chunk);
        } else {
          bufferedChunks.push(chunk);
        }
      });

      void GhosttyTerminalSurface.create(target, {
        beforeKey: (event) => {
          if (event.ctrlKey && !event.altKey && event.code === "Backquote") {
            return false;
          }
          return true;
        },
        font: { size: 12 },
        onBinary: (data) => sendTerminalInput(terminalId, data),
        onData: (data) => sendTerminalInput(terminalId, data),
        onLinkActivate: (url) => {
          window.open(url, "_blank", "noopener,noreferrer");
        },
        onReply: (data) => sendTerminalInput(terminalId, data),
        onResize: (cols, rows) => sendTerminalResize(terminalId, cols, rows),
        onSelectionChange: () => {},
        theme: SAKTI_TERMINAL_THEME,
        visible: props.visible,
      })
        .then((created) => {
          if (disposed) {
            created.dispose();
            return;
          }
          surface = created;
          const initial = scrollbackForTerminal(terminalId);
          if (initial.length > 0) {
            created.write(initial);
          }
          for (const chunk of bufferedChunks.splice(0)) {
            created.write(chunk);
          }
          if (props.visible) {
            created.focus();
          }
        })
        .catch((error: unknown) => {
          if (!disposed) {
            props.onSurfaceError?.(
              error instanceof Error
                ? error.message
                : "Unable to initialize libghostty-vt"
            );
          }
        });

      onCleanup(() => {
        disposed = true;
        unsubscribeOutput();
        surface?.dispose();
        surface = null;
      });
    }
  );

  createEffect(
    () => props.visible,
    (visible) => {
      surface?.setVisible(visible);
      if (visible) {
        surface?.focus();
      }
    }
  );

  return (
    <div
      class="relative size-full overflow-hidden"
      data-terminal-surface={props.terminalId}
      ref={mountEl}
    />
  );
};
