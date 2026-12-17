import { Text, View } from "nsh";
import { Button, Tooltip } from "nsh/base";
import type { Script, ScriptProject, ScriptSplit, useMissionScripts } from "./useMissionScripts";

type Scripts = ReturnType<typeof useMissionScripts>;

function ControlButton(props: {
  label: string;
  glyph: string;
  disabled?: boolean;
  onPress: () => void;
}) {
  return (
    <Button
      accessibilityLabel={props.label}
      disabled={props.disabled}
      onPress={props.onPress}
      class="size-6 shrink-0 items-center justify-center rounded-md hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring disabled:opacity-50"
    >
      <Text class="text-xs text-foreground">{props.glyph}</Text>
      <Tooltip placement="right">
        <Text class="rounded-md bg-popover px-2 py-1 text-xs text-foreground">{props.label}</Text>
      </Tooltip>
    </Button>
  );
}

function ScriptRow(props: {
  item: Script;
  scripts: Scripts;
  onFocus?: () => void;
  unavailable?: boolean;
}) {
  const selected = () => {
    const active = props.scripts.selected();
    return active?.kind === "script" && active.id === props.item.id;
  };
  const run = () => props.scripts.findRun(props.item.id);
  const running = () => run()?.state === "running";
  const busy = () => props.scripts.busy(props.item.id);
  function focus() {
    if (props.onFocus) props.onFocus();
    else props.scripts.selectScript(props.item.id);
  }
  return (
    <View class="min-w-0 flex-row items-center">
      <Button
        accessibilityLabel={"Open script " + props.item.name}
        onPress={focus}
        selected={selected()}
        class="min-h-7 min-w-0 flex-1 flex-row items-center gap-1.5 rounded-md px-1.5 hover:bg-muted selected:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
      >
        <Text class="text-xs text-muted-foreground">›_</Text>
        <Text class="max-w-[55%] shrink truncate text-sm text-foreground">{props.item.name}</Text>
        <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">
          {props.item.command}
        </Text>
        <If when={running()}>
          <View class="size-1.5 shrink-0 rounded-full bg-connected" accessibilityLabel="Running" />
        </If>
      </Button>
      <If when={running()}>
        <ControlButton
          label={"Stop " + props.item.name}
          glyph="■"
          disabled={busy()}
          onPress={() => void props.scripts.control(props.item.id, "stop")}
        />
      </If>
      <ControlButton
        label={(running() ? "Restart " : run() ? "Rerun " : "Run ") + props.item.name}
        glyph={run() ? "↻" : "▶"}
        disabled={props.unavailable || busy() || run()?.state === "cleanup_failed"}
        onPress={() => {
          focus();
          void props.scripts.control(props.item.id, running() ? "restart" : "run");
        }}
      />
    </View>
  );
}

function SplitGroup(props: { split: ScriptSplit; project: ScriptProject; scripts: Scripts }) {
  function focus() {
    props.scripts.selectSplit(props.project.id, props.split);
  }
  const selected = () => {
    const active = props.scripts.selected();
    return (
      active?.kind === "split" &&
      active.projectId === props.project.id &&
      active.split.name === props.split.name
    );
  };
  return (
    <View>
      <Button
        accessibilityLabel={"Open " + props.split.name + " split"}
        onPress={focus}
        selected={selected()}
        class="min-h-7 min-w-0 flex-row items-center gap-2 rounded-md bg-card px-1.5 py-1.5 hover:bg-muted selected:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
      >
        <Text class="text-xs text-muted-foreground">◫</Text>
        <Text class="min-w-0 flex-1 truncate text-sm text-foreground">{props.split.name}</Text>
      </Button>
      <View class="ml-2 border-l border-border pl-2">
        <Each of={props.split.script_ids} key={(id) => id}>
          {(id) => (
            <If when={props.project.scripts.find((script) => script.id === id())}>
              {(script) => <ScriptRow item={script()} scripts={props.scripts} onFocus={focus} />}
            </If>
          )}
        </Each>
      </View>
    </View>
  );
}

export function MissionScriptsSidebar(props: { scripts: Scripts }) {
  return (
    <View class="gap-2">
      <If when={props.scripts.error()}>
        {(message) => <Text class="px-1.5 text-xs text-warning">{message()}</Text>}
      </If>
      <If when={!props.scripts.current().projects.length && !props.scripts.error()}>
        <Text class="px-1.5 text-xs text-muted-foreground">Loading Mission scripts…</Text>
      </If>
      <Each of={props.scripts.current().projects} key={(project) => project.id}>
        {(project) => (
          <View class="gap-0.5">
            <Text class="px-1.5 text-xs font-semibold text-muted-foreground">{project().name}</Text>
            <If when={project().notice}>
              {(notice) => (
                <Text class="rounded-md bg-card px-1.5 py-1 text-xs text-muted-foreground">
                  {notice()}
                </Text>
              )}
            </If>
            <Each of={props.scripts.standaloneScripts(project())} key={(script) => script.id}>
              {(item) => (
                <ScriptRow item={item()} scripts={props.scripts} unavailable={!item().available} />
              )}
            </Each>
            <Each of={project().splits} key={(split) => split.name}>
              {(split) => (
                <SplitGroup project={project()} split={split()} scripts={props.scripts} />
              )}
            </Each>
          </View>
        )}
      </Each>
    </View>
  );
}
