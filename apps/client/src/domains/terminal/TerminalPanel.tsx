import { colorScheme, effect, Image, keymap, Scroll, signal, Text, untracked, View } from "nsh";
import {
  Button,
  ResizablePanel,
  ResizablePanelGroup,
  Terminal,
  Tooltip,
  type TerminalRef,
} from "nsh/base";
import theme from "~/theme.json";
import { useLocalShell } from "./useLocalShell";
import { ManagedTerminal } from "./ManagedTerminal";
import type { useMissionScripts } from "~/domains/scripts/useMissionScripts";
import { terminalShortcut, type useTerminalPanel } from "./useTerminalPanel";

function terminalIcon(selected: boolean) {
  const colors = theme.cssVars[colorScheme()];
  const stroke = selected ? colors.primary : colors["muted-foreground"];
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M4 5h16v14H4zM8 9l3 3-3 3m5 0h3" fill="none" stroke="${stroke}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
  return "data:image/svg+xml," + encodeURIComponent(svg);
}

type Panel = ReturnType<typeof useTerminalPanel>;

export function TerminalToggle(props: { panel: Panel; open: boolean }) {
  const panel = props.panel;
  const label = () => (props.open ? "Hide terminal" : "Show terminal");
  return (
    <Button
      ref={panel.setTrigger}
      accessibilityLabel={label()}
      expanded={props.open}
      onPress={panel.toggle}
      class="size-8 shrink-0 items-center justify-center rounded-md hover:bg-muted aria-expanded:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
    >
      <Image
        testID="terminal-toggle-icon"
        src={terminalIcon(props.open)}
        fadeDuration={0}
        class="size-5"
      />
      <Tooltip placement="bottom">
        <Text class="rounded-md bg-popover px-2 py-1 text-xs text-foreground">
          {label() + " · " + keymap.label(terminalShortcut)}
        </Text>
      </Tooltip>
    </Button>
  );
}

function ManualShell(props: {
  panel: Panel;
  fontFamily: string | null;
  cwd?: string;
  visible: boolean;
}) {
  const shell = useLocalShell(() => props.visible && props.panel.visible(), props.cwd);
  const terminal = signal<TerminalRef | null>(null);
  effect(() => {
    const node = terminal();
    if (node && props.visible) props.panel.setTerminal(node);
  });
  return (
    <View class={props.visible ? "min-h-0 min-w-0 flex-1" : "hidden"}>
      <If when={shell.status() === "exited" || shell.status() === "error"}>
        <View class="min-h-7 flex-row items-center gap-2 px-2">
          <Text class="text-xs text-muted-foreground">
            {shell.status() === "exited" ? "Shell exited" : "Shell unavailable"}
          </Text>
          <Button
            onPress={shell.restart}
            class="h-6 justify-center rounded-md px-2 hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
          >
            <Text class="text-xs text-foreground">New shell</Text>
          </Button>
        </View>
      </If>
      <If when={shell.notice()}>
        <Text class="px-2 py-1 text-xs text-warning" accessibilityLiveRegion="polite">
          {shell.notice()}
        </Text>
      </If>
      <Terminal
        fontFamily={props.fontFamily}
        ref={(node) => {
          shell.setTerminal(node);
          terminal.set(node);
        }}
        accessibilityLabel="Local terminal"
        accessibilityDescription="Use Alt+Shift+Up or Down to resize the panel."
        onResize={shell.resize}
        onData={shell.input}
        cursorClass="bg-foreground/60"
        class="min-h-0 min-w-0 flex-1 px-3 py-2 focus-visible:ring-1 focus-visible:ring-inset focus-visible:ring-ring"
      />
    </View>
  );
}

export function TerminalPanel(props: {
  panel: Panel;
  fontFamily: string | null;
  scripts: ReturnType<typeof useMissionScripts>;
  mission: string;
}) {
  const scripts = props.scripts;
  let openedHome = false;
  effect(() => {
    if (props.mission || !props.panel.visible() || openedHome) return;
    openedHome = true;
    if (!scripts.manuals().length) untracked(scripts.newTerminal);
  });
  effect(() => {
    if (!props.mission || !props.panel.visible() || scripts.selected()) return;
    const project = scripts.current().projects.find((item) => item.scripts.length > 0);
    if (!project) return;
    const group = project.splits[0];
    untracked(() => {
      if (group) scripts.selectSplit(project.id, group);
      else scripts.selectScript(project.scripts[0].id);
    });
  });
  const isManual = (id: string) => {
    const active = scripts.selected();
    return active?.kind === "manual" && active.id === id;
  };
  const scriptSelected = (id: string) => {
    const active = scripts.selected();
    return active?.kind === "script" && active.id === id;
  };
  const scriptId = () => {
    const active = scripts.selected();
    return active?.kind === "script" ? active.id : "";
  };
  const split = () => {
    const active = scripts.selected();
    return active?.kind === "split" ? active.split : null;
  };
  const projectManuals = (id: string) =>
    scripts.manuals().filter((entry) => entry.project?.id === id);
  const listItem =
    "min-h-7 min-w-0 flex-1 flex-row items-center gap-1 rounded-md px-1.5 hover:bg-muted selected:bg-selected focus-visible:ring-2 focus-visible:ring-ring";
  const iconButton =
    "size-6 shrink-0 items-center justify-center rounded-md hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring";
  const manualRow = (entry: () => ReturnType<typeof scripts.manuals>[number]) => (
    <View class="min-w-0 flex-row items-center">
      <Button
        accessibilityLabel={"Focus " + entry().name}
        selected={isManual(entry().id)}
        onPress={() => scripts.selectTerminal(entry().id)}
        class={listItem}
      >
        <Text class="min-w-0 flex-1 truncate text-xs text-foreground">{entry().name}</Text>
      </Button>
      <Button
        accessibilityLabel={"Close " + entry().name}
        onPress={() => scripts.closeTerminal(entry().id)}
        class={iconButton}
      >
        <Text class="text-xs text-muted-foreground">×</Text>
      </Button>
    </View>
  );
  return (
    <View testID="terminal-panel" class="min-h-0 min-w-0 flex-1 bg-background">
      <View class="h-8 shrink-0 flex-row items-center gap-2 border-b border-workspace-outline bg-dock px-3">
        <Text class="min-w-0 flex-1 truncate text-xs font-semibold text-foreground">Terminal</Text>
        <Button
          accessibilityLabel="New terminal"
          disabled={!scripts.canOpenTerminal()}
          onPress={scripts.newTerminal}
          class={iconButton}
        >
          <Text class="text-sm text-foreground">+</Text>
        </Button>
        <Button
          accessibilityLabel="Hide terminal panel"
          onPress={props.panel.toggle}
          class={iconButton}
        >
          <Text class="text-sm text-muted-foreground">×</Text>
        </Button>
      </View>
      <View class="min-h-0 min-w-0 flex-1 flex-row">
        <View class="min-h-0 min-w-0 flex-1">
          <If when={scripts.error()}>
            {(error) => <Text class="px-2 py-1 text-xs text-warning">{error()}</Text>}
          </If>
          <Each of={scripts.allManuals()} key={(entry) => entry.id}>
            {(entry) => (
              <ManualShell
                panel={props.panel}
                fontFamily={props.fontFamily}
                cwd={entry().project?.directory ?? undefined}
                visible={entry().mission === props.mission && isManual(entry().id)}
              />
            )}
          </Each>
          <If when={scriptId()}>
            {(id) => <ManagedTerminal id={id()} scripts={scripts} fontFamily={props.fontFamily} />}
          </If>
          <If when={split()}>
            {(value) => (
              <ResizablePanelGroup
                axis="horizontal"
                class="min-h-0 flex-1"
                handleAccessibilityLabel="Resize script panes"
                handleClass="bg-border group-hover:bg-primary group-active:bg-primary"
              >
                <Each of={value().script_ids} key={(id) => id}>
                  {(id) => (
                    <ResizablePanel minSize={80} class="min-h-0 min-w-0">
                      <ManagedTerminal id={id()} scripts={scripts} fontFamily={props.fontFamily} />
                    </ResizablePanel>
                  )}
                </Each>
              </ResizablePanelGroup>
            )}
          </If>
          <If when={!scripts.selected()}>
            <Text class="px-3 py-2 text-xs text-muted-foreground">
              Run a script or open a terminal.
            </Text>
          </If>
        </View>
        <Scroll
          class="min-h-0 w-36 shrink-0 border-l border-workspace-outline bg-sidebar"
          contentClass="gap-1 p-1.5"
        >
          <Each of={scripts.current().projects} key={(project) => project.id}>
            {(project) => (
              <If
                when={
                  project().splits.length +
                    scripts.standaloneScripts(project()).length +
                    projectManuals(project().id).length >
                  0
                }
              >
                <Text class="px-1.5 pt-1 text-xs font-semibold text-muted-foreground">
                  {project().name}
                </Text>
                <Each of={project().splits} key={(entry) => entry.name}>
                  {(entry) => (
                    <Button
                      accessibilityLabel={"Focus split " + entry().name}
                      selected={
                        split()?.name === entry().name &&
                        split()?.script_ids[0] === entry().script_ids[0]
                      }
                      class={listItem}
                      onPress={() => scripts.selectSplit(project().id, entry())}
                    >
                      <Text class="text-xs text-muted-foreground">◫</Text>
                      <Text class="min-w-0 flex-1 truncate text-xs text-foreground">
                        {entry().name}
                      </Text>
                      <If
                        when={entry().script_ids.some(
                          (id) => scripts.findRun(id)?.state === "running",
                        )}
                      >
                        <View
                          class="size-1.5 shrink-0 rounded-full bg-connected"
                          accessibilityLabel="Running"
                        />
                      </If>
                    </Button>
                  )}
                </Each>
                <Each of={scripts.standaloneScripts(project())} key={(tab) => tab.id}>
                  {(tab) => (
                    <Button
                      accessibilityLabel={"Focus script " + tab().name}
                      selected={scriptSelected(tab().id)}
                      class={listItem}
                      onPress={() => scripts.selectScript(tab().id)}
                    >
                      <Text class="min-w-0 flex-1 truncate text-xs text-foreground">
                        {tab().name}
                      </Text>
                      <If when={scripts.findRun(tab().id)?.state === "running"}>
                        <View
                          class="size-1.5 shrink-0 rounded-full bg-connected"
                          accessibilityLabel="Running"
                        />
                      </If>
                    </Button>
                  )}
                </Each>
                <Each of={projectManuals(project().id)} key={(entry) => entry.id}>
                  {manualRow}
                </Each>
              </If>
            )}
          </Each>
          <Each
            of={scripts
              .manuals()
              .filter(
                (entry) =>
                  !entry.project ||
                  !scripts.current().projects.some((p) => p.id === entry.project?.id),
              )}
            key={(entry) => entry.id}
          >
            {manualRow}
          </Each>
        </Scroll>
      </View>
    </View>
  );
}
