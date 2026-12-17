import { cleanup, effect, signal, untracked } from "nsh";
import type { TerminalRef } from "nsh/base";
import { LocalTerminal } from "sakti-local-terminal";

function message(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

export function useLocalShell(visible: () => boolean, cwd?: string) {
  const status = signal<"idle" | "running" | "exited" | "error">("idle");
  const notice = signal("");
  let terminal: TerminalRef | undefined;
  let session: LocalTerminal | undefined;
  let dimensions: { cols: number; rows: number } | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let decoder = new TextDecoder();

  function stop() {
    clearTimeout(timer);
    timer = undefined;
    session?.dispose();
    session = undefined;
  }

  function fail(error: unknown) {
    stop();
    notice.set(message(error));
    status.set("error");
  }

  function poll() {
    if (!session) return;
    try {
      const output = session.poll();
      const text = decoder.decode(output.bytes, { stream: !output.exited });
      if (text) terminal?.write(text);
      if (output.exited) {
        stop();
        status.set("exited");
      } else {
        timer = setTimeout(poll, output.bytes.length ? 8 : 25);
      }
    } catch (error) {
      fail(error);
    }
  }

  function start() {
    if (!terminal || !dimensions || session) return;
    try {
      session = new LocalTerminal(dimensions.cols, dimensions.rows, cwd);
      decoder = new TextDecoder();
      notice.set("");
      terminal.reset();
      status.set("running");
      poll();
    } catch (error) {
      fail(error);
    }
  }

  effect(() => {
    if (visible() && status() === "idle") untracked(start);
  });
  cleanup(stop);

  return {
    status,
    notice,
    restart() {
      start();
      terminal?.focus();
    },
    setTerminal(node: TerminalRef) {
      terminal = node;
    },
    resize({ cols, rows }: { cols: number; rows: number }) {
      if (!cols || !rows) return;
      dimensions = { cols, rows };
      if (session) {
        try {
          session.resize(cols, rows);
        } catch (error) {
          fail(error);
        }
      } else if (visible() && status() === "idle") {
        start();
      }
    },
    input({ data }: { data: string }) {
      try {
        session?.input(data);
      } catch (error) {
        notice.set(message(error));
      }
    },
  };
}
