import { signal, Text, View } from "nsh";
import { ChatComposer } from "~/domains/chat/components/ChatComposer";
import { ChatTurn } from "~/domains/chat/components/ChatTurn";
import { ChatWindow } from "~/domains/chat/components/ChatWindow";
import type { ChatDocument } from "~/domains/chat/components/ExploreRunTabs";
import type { ReferenceScope } from "~/domains/mission/specify/references";
import { ActionButton } from "~/shared/ui/plan-controls";
import { useWorkerConversation } from "./useWorkerConversation";
import { useWorkerModel } from "./useWorkerModel";
import { WorkerModelMarker } from "./WorkerModelMarker";
import { WorkerHandoff } from "./WorkerHandoff";
import type { WorkerTarget } from "./wire";

export function WorkerChatPanel(props: {
  target: WorkerTarget;
  title: string;
  project: string;
  visible: boolean;
  current: boolean;
  projects: ReferenceScope["projects"];
  onOpenDocument: (document: ChatDocument) => void;
}) {
  const chat = useWorkerConversation(
    props.target,
    () => props.visible,
    () => props.current,
  );
  const confirmFinish = signal(false);
  const model = useWorkerModel(chat, () => props.visible);
  const userState = () => chat.data()?.user_control?.state;
  const unsentText = () => {
    const last = chat.data()?.messages.at(-1);
    return last?.selection && last.status === "undelivered" && !chat.draft()
      ? last.text
      : undefined;
  };
  return (
    <View class="min-h-0 flex-1">
      <View class="min-h-10 flex-row flex-wrap items-center gap-2 border-b border-workspace-outline px-4 py-2">
        <Text class="text-sm font-semibold text-foreground">{props.title}</Text>
        <Text class="text-xs text-muted-foreground">{props.project}</Text>
        <Text class="ml-auto text-xs text-muted-foreground" accessibilityLiveRegion="polite">
          {!props.current
            ? "Previous attempt"
            : chat.data()?.chat_state === "closed"
              ? "Chat finished"
              : chat.finished()
                ? "Closing chat"
                : userState() === "stopping"
                  ? "Stopping…"
                  : userState() === "stop_unconfirmed"
                    ? "Stop unconfirmed"
                    : userState() === "stopped"
                      ? "Stopped by you"
                      : "Worker"}
        </Text>
        <If when={chat.canStop()}>
          <ActionButton
            label="Stop Worker"
            variant="secondary"
            size="compact"
            onPress={() => void chat.control("stop")}
          />
        </If>
        <If when={chat.canResume()}>
          <ActionButton
            label="Resume Worker"
            variant="secondary"
            size="compact"
            onPress={() => void chat.control("resume")}
          />
        </If>
        <If when={props.current && chat.data()?.user_control?.can_request_help}>
          <ActionButton
            label="Ask Leader for help"
            variant="secondary"
            size="compact"
            disabled={chat.pending() || !!chat.uncertain()}
            onPress={() => void chat.control("help")}
          />
        </If>
        <If when={chat.data()?.user_control?.help_requested}>
          <Text class="text-xs text-muted-foreground">Help requested</Text>
        </If>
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
        renderTurn={(turn) => (
          <ChatTurn
            turn={turn()}
            opening={
              <If when={turn().modelChange}>
                {(change) => <WorkerModelMarker {...change()} agents={model.picker.agents()} />}
              </If>
            }
          />
        )}
        transcriptId={"worker-transcript-" + props.target.attempt}
        composerId={"worker-composer-" + props.target.attempt}
        label={props.title + " conversation"}
        introduction={
          <WorkerHandoff
            target={props.target}
            projects={props.projects}
            visible={props.visible}
            started={(chat.data()?.replies.length ?? 0) > 0}
            onOpenDocument={props.onOpenDocument}
          />
        }
        showComposer={
          chat.showComposer() || (props.current && userState() === "stopped" && !!model.current())
        }
        empty={
          <Text class="text-sm text-muted-foreground">
            {chat.data() ? "No messages in this attempt." : "Loading Worker chat…"}
          </Text>
        }
        composer={
          <View class="gap-2">
            <If when={unsentText()}>
              {(text) => (
                <View class="flex-row items-center justify-end">
                  <ActionButton
                    label="Use unsent text"
                    variant="secondary"
                    size="compact"
                    onPress={() => chat.draft.set(text())}
                  />
                </View>
              )}
            </If>
            <If when={model.current()}>
              {(current) => (
                <If when={model.pending()}>
                  {(next) => (
                    <WorkerModelMarker
                      from={current()}
                      to={next()}
                      pending
                      agents={model.picker.agents()}
                    />
                  )}
                </If>
              )}
            </If>
            <If when={model.confirming()}>
              <View class="flex-row flex-wrap items-center justify-end gap-2">
                <ActionButton
                  label="Keep editing"
                  variant="secondary"
                  onPress={() => model.confirming.set(false)}
                />
                <ActionButton label="Handoff and send" onPress={() => model.send(true)} />
              </View>
            </If>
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
              disabled={chat.pending() || !!chat.uncertain()}
              value={chat.draft()}
              canSend={model.canSend()}
              picker={model.current() ? model.picker : undefined}
              defaultSelection={model.current()}
              onChange={chat.draft.set}
              onSend={() => model.send()}
            />
          </View>
        }
      />
    </View>
  );
}
