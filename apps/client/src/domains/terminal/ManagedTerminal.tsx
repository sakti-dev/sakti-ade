import { effect, signal, Text, View } from "nsh";
import { Terminal, type TerminalRef } from "nsh/base";
import type { useMissionScripts } from "~/domains/scripts/useMissionScripts";

export function ManagedTerminal(props: {
  id: string;
  scripts: ReturnType<typeof useMissionScripts>;
  fontFamily: string | null;
}) {
  const terminal = signal<TerminalRef | null>(null);
  const run = () => props.scripts.findRun(props.id);
  let previous = "";
  let generation = "";
  effect(() => {
    const view = terminal();
    const current = run();
    if (!view) return;
    const text = current ? "$ " + current.command + "\n" + (current.output ?? "") : "";
    if (generation !== (current?.run_id ?? "") || !text.startsWith(previous)) {
      view.reset();
      previous = "";
      generation = current?.run_id ?? "";
    }
    if (text !== previous) view.write(text.slice(previous.length).replace(/\r?\n/g, "\r\n"));
    previous = text;
  });
  const status = () => {
    const current = run();
    switch (current?.state) {
      case "running":
        return "Running";
      case "finished":
        return "Finished";
      case "failed":
        return current.exit_code === null ? "Failed" : "Exit " + current.exit_code;
      case "stopped":
        return "Stopped";
      case "cleanup_failed":
        return "Process cleanup failed";
      default:
        return "Not started";
    }
  };
  const name = () => run()?.name ?? props.id.split(":").slice(1).join(":");
  return (
    <View class="min-h-0 min-w-0 flex-1">
      <View class="min-h-8 shrink-0 flex-row items-center gap-2 border-b border-workspace-outline bg-dock px-2">
        <Text class="min-w-0 flex-1 truncate text-xs font-semibold text-foreground">{name()}</Text>
        <Text class="shrink-0 text-xs text-muted-foreground">{status()}</Text>
      </View>
      <Terminal
        ref={terminal.set}
        fontFamily={props.fontFamily}
        accessibilityLabel={name() + " output"}
        class="min-h-0 min-w-0 flex-1 px-2 py-1"
      />
    </View>
  );
}
