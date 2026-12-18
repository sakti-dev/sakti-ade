import { colorScheme, Image, Scroll, Text, View } from "nsh";
import { Button, Tree, type TreeRef } from "nsh/base";
import { Tooltip } from "~/shared/ui/Tooltip";
import { DisclosureChevron } from "~/shared/ui/DisclosureChevron";
import { workspaceSidebarWidth } from "~/domains/workspace/workspace-layout";
import theme from "~/theme.json";
import { scriptsById, scriptTree, splitId } from "./sampleScripts";
import { MissionScriptsSidebar } from "./MissionScriptsSidebar";
import type { useMissionScripts } from "./useMissionScripts";

const glyphs = {
  service: "M4 4h16v16H4zM4 12h16M7 8h2m-2 8h2",
  app: "M3 4h18v16H3zM3 8h18",
  logs: "M5 3h14v14l-4 4H5zM8 8h8m-8 4h8m-8 4h4",
  split: "M3 4h18v16H3zM12 4v16",
};

function scriptIcon(name: keyof typeof glyphs) {
  const colors = theme.cssVars[colorScheme()];
  const stroke = name === "split" ? colors.primary : colors["muted-foreground"];
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="${glyphs[name]}" fill="none" stroke="${stroke}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>`;
  return "data:image/svg+xml," + encodeURIComponent(svg);
}

export function ScriptsSidebar(props: {
  visible: boolean;
  treeRef: (node: TreeRef) => void;
  onPreview: () => void;
  preview: boolean;
  scripts: ReturnType<typeof useMissionScripts>;
}) {
  return (
    <View
      class={props.visible ? "min-h-0 shrink-0 bg-sidebar px-2.5" : "hidden"}
      style={{ width: workspaceSidebarWidth() }}
    >
      <View class="h-9 flex-row items-center justify-between px-[3px]">
        <Text class="text-sm font-semibold text-foreground">Scripts</Text>
        <If when={props.preview}>
          <Text class="text-xs text-muted-foreground">Sample scripts</Text>
        </If>
      </View>
      <If
        when={!props.preview}
        else={
          <Tree
            ref={props.treeRef}
            accessibilityLabel="Scripts"
            items={scriptTree}
            defaultExpanded={[splitId]}
            reveal
            class="min-h-0 flex-1"
            listClass="gap-0.5"
            itemClass="group min-h-7 rounded-md hover:bg-muted selected:bg-selected focus-visible:ring-2 focus-visible:ring-ring"
            renderItem={(entry) => {
              const script = scriptsById.get(entry.id);
              return (
                <View
                  class="relative min-h-7 min-w-0 flex-1 flex-row items-center gap-1.5 px-1.5"
                  style={{ paddingLeft: 6 + entry.depth * 12 }}
                >
                  <If when={entry.depth > 0}>
                    <View class="pointer-events-none absolute inset-y-0 left-3 w-px bg-border" />
                  </If>
                  <If
                    when={script}
                    else={
                      <>
                        <Tooltip placement="right" label="Preview split">
                          <Button
                            accessibilityLabel="Preview app and logs split"
                            class="h-7 w-4 shrink-0 items-center justify-center rounded-sm hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
                            onPress={props.onPreview}
                          >
                            <Image src={scriptIcon("split")} fadeDuration={0} class="size-4" />
                          </Button>
                        </Tooltip>
                        <Text class="min-w-0 flex-1 truncate text-sm text-foreground">
                          {entry.label}
                        </Text>
                        <DisclosureChevron followRow />
                      </>
                    }
                  >
                    {(item) => (
                      <>
                        <Image src={scriptIcon(item().icon)} fadeDuration={0} class="size-4" />
                        <Text class="shrink-0 text-sm text-foreground">{entry.label}</Text>
                        <Text class="min-w-0 flex-1 truncate text-xs text-muted-foreground">
                          {item().command}
                        </Text>
                      </>
                    )}
                  </If>
                </View>
              );
            }}
          />
        }
      >
        <Scroll class="min-h-0 flex-1">
          <If
            when={props.scripts.scope()}
            else={
              <Text class="px-2 py-2 text-xs text-muted-foreground">
                Open a Project to see scripts.
              </Text>
            }
          >
            <MissionScriptsSidebar scripts={props.scripts} />
          </If>
        </Scroll>
      </If>
    </View>
  );
}
