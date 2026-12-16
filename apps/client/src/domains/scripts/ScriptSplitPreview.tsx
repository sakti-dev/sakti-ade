import { Text, View } from "nsh";
import { Button, ResizablePanel, ResizablePanelGroup } from "nsh/base";
import { splitScripts } from "./sampleScripts";

export function ScriptSplitPreview(props: { onClose: () => void }) {
  return (
    <View class="min-h-0 min-w-0 flex-1 bg-background">
      <View class="h-8 shrink-0 flex-row items-center gap-2 border-b border-workspace-outline bg-dock px-3">
        <Text class="flex-1 text-xs font-semibold text-foreground">Script preview</Text>
        <Button
          accessibilityLabel="Close script preview"
          onPress={props.onClose}
          class="size-6 items-center justify-center rounded-md hover:bg-muted focus-visible:ring-2 focus-visible:ring-ring"
        >
          <Text class="text-sm text-muted-foreground">×</Text>
        </Button>
      </View>
      <ResizablePanelGroup
        axis="horizontal"
        class="min-h-0 flex-1"
        handleAccessibilityLabel="Resize script panes"
        handleClass="bg-border group-hover:bg-primary group-active:bg-primary"
      >
        <Each of={splitScripts} key={(script) => script.id}>
          {(script) => (
            <ResizablePanel minSize={100} class="min-h-0 min-w-0 gap-2 px-3 py-2">
              <Text class="text-xs font-semibold text-foreground">{script().label}</Text>
              <Text class="font-mono text-xs text-muted-foreground">{`$ ${script().command}`}</Text>
            </ResizablePanel>
          )}
        </Each>
      </ResizablePanelGroup>
    </View>
  );
}
