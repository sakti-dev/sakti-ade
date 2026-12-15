import { Scroll, Text, View } from "nsh";
import type { ConversationLink } from "../captain/hooks/useCaptainConversation";

const labels: Record<ConversationLink | "preview", string> = {
  loading: "Loading conversation…",
  online: "Local Host",
  reconnecting: "Reconnecting to Host…",
  preview: "Sample Missions",
};

const sampleUsage = [
  { name: "Pi", fiveHour: 6, weekly: 26 },
  { name: "Codex", fiveHour: 0, weekly: 50 },
] as const;

export function WorkspaceStatusBar(props: { connection: ConversationLink | "preview" }) {
  return (
    <View class="h-[23px] shrink-0 flex-row items-center gap-[9px] border-t border-workspace-outline bg-dock px-[9px]">
      <Scroll horizontal scrollbar={false} class="min-w-0 flex-1 self-stretch">
        <View class="h-[22px] flex-row items-center gap-2.5">
          <Text class="shrink-0 text-[10.5px] text-muted-foreground">Sample usage</Text>
          <Each of={sampleUsage} key={(provider) => provider.name}>
            {(provider) => (
              <View class="shrink-0 flex-row items-center gap-1">
                <Text class="text-[10.5px] font-medium text-foreground">{provider().name}</Text>
                <View class="h-[7px] w-[21px] justify-center overflow-hidden rounded-full border border-input">
                  <View
                    class="h-full rounded-full bg-primary"
                    style={{ width: (19 * provider().fiveHour) / 100 }}
                  />
                </View>
                <Text class="text-[10.5px] text-muted-foreground">
                  {`${provider().fiveHour}% 5h · ${provider().weekly}% wk`}
                </Text>
              </View>
            )}
          </Each>
        </View>
      </Scroll>
      <View class="shrink-0 flex-row items-center gap-[5px]">
        <View
          class={
            "size-[5px] shrink-0 rounded-full " +
            (props.connection === "online" ? "bg-connected" : "bg-muted-foreground")
          }
        />
        <Text class="text-[10.5px] text-muted-foreground" accessibilityLiveRegion="polite">
          {labels[props.connection]}
        </Text>
      </View>
    </View>
  );
}
