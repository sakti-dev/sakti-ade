import { Text, View, type JSX } from "nsh";
import type { ChatTurnModel } from "../model";
import type { ExploreRun } from "~/contracts/chat";
import { TurnActivity, TurnFileChanges } from "../parts/TurnActivity";
import { ChatMarkdown } from "./ChatMarkdown";
import { ActivityDisclosure } from "../parts/ActivityDisclosure";
import { StreamedActivity } from "../parts/StreamedActivity";

export function ChatTurn(props: {
  turn: ChatTurnModel;
  userLabel?: string;
  onOpenExplore?: (run: ExploreRun) => void;
  opening?: JSX.Element;
  provenance?: JSX.Element;
  afterReply?: JSX.Element;
  showFileActivity?: boolean;
}) {
  const turn = () => props.turn;
  return (
    <View class="w-full max-w-[890px] gap-4 self-center py-2">
      {props.opening}
      <If when={turn().userText}>
        <View class="max-w-[80%] self-end gap-1 rounded-xl rounded-br-sm bg-composer px-3 py-2">
          <Text class="text-right text-xs font-medium text-muted-foreground">
            {props.userLabel ?? "You"}
          </Text>
          <Text class="text-sm leading-5 text-foreground">{turn().userText}</Text>
          {props.provenance}
        </View>
      </If>
      <If
        when={
          turn().reply ||
          turn().status !== "completed" ||
          turn().error ||
          turn().activity ||
          turn().stream?.length
        }
      >
        <View class="gap-2">
          <View class="flex-row items-center gap-2">
            <View class="size-7 items-center justify-center rounded-lg bg-secondary">
              <Text accessible={false} class="text-base text-primary">
                ✧
              </Text>
            </View>
            <Text class="text-sm font-semibold text-foreground">{turn().author}</Text>
            <If
              when={
                !turn().stream?.length &&
                !turn().activity &&
                (turn().status === "queued" || turn().status === "running")
              }
            >
              <Text class="text-xs text-muted-foreground">
                {turn().status === "queued" ? "Queued" : "Working…"}
              </Text>
            </If>
          </View>
          <If
            when={turn().stream?.length}
            else={
              <>
                <If when={turn().activity}>
                  {(activity) => (
                    <TurnActivity
                      activity={activity()}
                      running={turn().status === "running"}
                      onOpenExplore={props.onOpenExplore}
                    />
                  )}
                </If>
                <If when={turn().reply}>
                  <ChatMarkdown markdown={turn().reply} streaming={turn().status === "running"} />
                </If>
              </>
            }
          >
            <StreamedActivity
              frames={turn().stream ?? []}
              running={turn().status === "running"}
              reply={turn().reply}
              onOpenExplore={props.onOpenExplore}
            />
          </If>
          <If when={props.showFileActivity !== false ? turn().activity : undefined}>
            {(activity) => <TurnFileChanges activity={activity()} />}
          </If>
          <If
            when={
              turn().error ||
              turn().status === "interrupted" ||
              turn().status === "failed" ||
              turn().status === "cancelled"
            }
          >
            <View class="gap-1 rounded-xl border border-border bg-card p-3">
              <Text class="text-sm font-semibold text-destructive">
                {turn().status === "interrupted"
                  ? "Interrupted"
                  : turn().status === "cancelled"
                    ? "Cancelled"
                    : "Failed"}
              </Text>
              <If when={turn().error}>
                <Text class="text-sm text-muted-foreground">{turn().error}</Text>
              </If>
              <If when={turn().errorDetail}>
                <ActivityDisclosure label="Provider error details">
                  <Text class="text-sm text-muted-foreground">{turn().errorDetail}</Text>
                </ActivityDisclosure>
              </If>
            </View>
          </If>
        </View>
      </If>
      {props.afterReply}
    </View>
  );
}
