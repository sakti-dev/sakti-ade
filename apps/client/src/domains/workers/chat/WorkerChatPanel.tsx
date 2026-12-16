import { signal, Text, View } from "nsh";
import { ChatComposer } from "~/domains/chat/components/ChatComposer";
import { ChatTurn } from "~/domains/chat/components/ChatTurn";
import { ChatWindow } from "~/domains/chat/components/ChatWindow";
import { ActionButton } from "~/shared/ui/plan-controls";
import { useWorkerConversation } from "./useWorkerConversation";
import type { WorkerTarget } from "./wire";

export function WorkerChatPanel(props: {
  target: WorkerTarget;
  title: string;
  project: string;
  visible: boolean;
  current: boolean;
}) {
  const chat = useWorkerConversation(
    props.target,
    () => props.visible,
    () => props.current,
  );
  const confirmFinish = signal(false);
  return (
    <View class="min-h-0 flex-1">
      <View class="min-h-10 flex-row flex-wrap items-center gap-2 border-b border-workspace-outline px-4 py-2">
        <Text class="text-sm font-semibold text-foreground">{props.title}</Text>
        <Text class="text-xs text-muted-foreground">{props.project}</Text>
        <Text class="ml-auto text-xs text-muted-foreground">
          {!props.current
            ? "Previous attempt"
            : chat.data()?.chat_state === "closed"
              ? "Chat finished"
              : chat.finished()
                ? "Closing chat"
                : "Worker"}
        </Text>
      </View>
      <If when={chat.notice() || chat.uncertain()}>
        <View class="flex-row flex-wrap items-center gap-2 px-4 py-2">
          <Text class="text-xs text-muted-foreground" accessibilityLiveRegion="polite">
            {chat.notice()}
          </Text>
          <If when={chat.uncertain()}>
            <ActionButton
              label="Retry same Worker request"
              variant="secondary"
              disabled={chat.pending()}
              onPress={chat.retry}
            />
          </If>
          <ActionButton
            label="Refresh Worker chat"
            variant="secondary"
            disabled={chat.pending()}
            onPress={chat.refresh}
          />
        </View>
      </If>
      <ChatWindow
        turns={chat.turns()}
        keyOf={(turn) => turn.id}
        renderTurn={(turn) => <ChatTurn turn={turn()} />}
        transcriptId={"worker-transcript-" + props.target.attempt}
        composerId={"worker-composer-" + props.target.attempt}
        label={props.title + " conversation"}
        showComposer={chat.showComposer()}
        empty={
          <Text class="text-sm text-muted-foreground">
            {chat.data() ? "No messages in this attempt." : "Loading Worker chat…"}
          </Text>
        }
        composer={
          <View class="gap-2">
            <If when={chat.canFinish()}>
              <View class="flex-row flex-wrap items-center justify-end gap-2">
                <If
                  when={confirmFinish()}
                  else={
                    <ActionButton
                      label="Finish Worker chat"
                      variant="secondary"
                      onPress={() => confirmFinish.set(true)}
                    />
                  }
                >
                  <Text class="text-xs text-muted-foreground">
                    Queued messages can still finish.
                  </Text>
                  <ActionButton
                    label="Keep chat open"
                    variant="secondary"
                    onPress={() => confirmFinish.set(false)}
                  />
                  <ActionButton
                    label="Confirm finish"
                    onPress={() => {
                      confirmFinish.set(false);
                      void chat.finish();
                    }}
                  />
                </If>
              </View>
            </If>
            <ChatComposer
              inputId={"worker-message-" + props.target.attempt}
              label="Message Worker"
              placeholder="Message Worker"
              showTools={false}
              modelPicker={<></>}
              disabled={chat.pending() || !!chat.uncertain()}
              value={chat.draft()}
              canSend={chat.canSend()}
              onChange={chat.draft.set}
              onSend={chat.send}
            />
          </View>
        }
      />
    </View>
  );
}
