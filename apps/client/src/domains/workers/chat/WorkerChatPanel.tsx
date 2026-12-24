import { signal, Text, View } from "nsh";
import { ComposerModelPicker } from "~/domains/agents/ComposerModelPicker";
import { ChatComposer } from "~/domains/chat/components/ChatComposer";
import type { PermissionControl } from "~/domains/chat/permission-control";
import { ChatTurn } from "~/domains/chat/components/ChatTurn";
import { ChatWindow } from "~/domains/chat/components/ChatWindow";
import { useChatStream } from "~/domains/chat/useChatStream";
import { pendingApprovalIds } from "~/domains/chat/stream-wire";
import type { ChatDocument } from "~/domains/chat/components/ExploreRunTabs";
import type { ReferenceScope } from "~/domains/mission/specify/references";
import { ActionButton } from "~/shared/ui/plan-controls";
import { SpecificationDocuments } from "~/domains/mission/specify/SpecificationDocuments";
import { ChangesCard } from "~/domains/repository/changes/ChangesCard";
import { useMissionGit } from "~/domains/repository/mission-git/useMissionGit";
import { useWorkerConversation } from "./useWorkerConversation";
import { useWorkerModel } from "./useWorkerModel";
import { WorkerModelMarker } from "./WorkerModelMarker";
import { useWorkerHandoff, WorkerHandoff } from "./WorkerHandoff";
import type { WorkerTarget } from "./wire";

export function WorkerChatPanel(props: {
  target: WorkerTarget;
  title: string;
  project: string;
  visible: boolean;
  current: boolean;
  projects: ReferenceScope["projects"];
  permission?: PermissionControl;
  onOpenDocument: (document: ChatDocument) => void;
}) {
  const stream = useChatStream(() =>
    props.visible ? { scope: "worker", id: props.target.attempt } : undefined,
  );
  const chat = useWorkerConversation(
    props.target,
    () => props.visible,
    () => props.current,
  );
  const git = useMissionGit(
    () => props.target.mission,
    () => props.visible && !!chat.data()?.replies.length,
    () => ({ key: "attempt", id: props.target.attempt }),
  );
  const changes = () =>
    (git.current()?.projects ?? []).map((project) => ({
      ...project,
      files: project.files.map((file) => ({
        ...file,
        variants: file.variants.map((variant) => ({ ...variant, title: props.title })),
      })),
    }));
  const confirmFinish = signal(false);
  const model = useWorkerModel(chat, () => props.visible);
  const handoff = useWorkerHandoff({
    target: props.target,
    get projects() {
      return props.projects;
    },
    get visible() {
      return props.visible;
    },
    get started() {
      return (chat.data()?.replies.length ?? 0) > 0;
    },
  });
  const userState = () => chat.data()?.user_control?.state;
  const status = () => {
    if (!props.current) return "Previous attempt";
    if (chat.data()?.chat_state === "closed") return "Chat finished";
    if (chat.finished()) return "Closing chat";
    switch (userState()) {
      case "stopping":
        return "Stopping…";
      case "stop_unconfirmed":
        return "Stop unconfirmed";
      case "stopped":
        return "Stopped by you";
      default:
        return "";
    }
  };
  const helpAvailable = () => props.current && !!chat.data()?.user_control?.can_request_help;
  const stoppable = () =>
    props.current && !!chat.data()?.user_control?.can_stop && !chat.finished();
  const action = () => (stoppable() ? (chat.draft().trim() ? "steer" : "stop") : "send");
  function send(confirmed = false) {
    const reply = chat.data()?.replies.findLast(({ running }) => running);
    model.send(confirmed, pendingApprovalIds(stream().get(reply?.operation_id ?? "")));
  }
  const unsentText = () => {
    const last = chat.data()?.messages.at(-1);
    return last?.selection && last.status === "undelivered" && !chat.draft()
      ? last.text
      : undefined;
  };
  return (
    <View class="min-h-0 flex-1">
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
            turn={{ ...turn(), stream: stream().get(turn().operationId ?? "") }}
            showFileActivity={false}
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

        context={{
          visible: props.visible,
          title: props.title,
          workerAttempt: props.target.attempt,
          scope:
            props.project +
            " · Attempt " +
            props.target.attempt.slice(0, 8) +
            (props.current ? "" : " · Previous attempt"),
          turns: chat.turns().map((turn) => ({
            ...turn,
            selection: turn.modelChange?.to,
          })),
          assignment: (
            <If when={handoff.assignment()}>
              {(item) => (
                <View class="gap-2">
                  <Text class="text-xs font-semibold text-muted-foreground">Leader handoff</Text>
                  <Text class="text-sm text-foreground">{item().objective}</Text>
                  <Each
                    of={[
                      ...item().requirements.constraints,
                      ...item().requirements.acceptance_criteria,
                    ]}
                    key={(_, index) => index}
                  >
                    {(line) => <Text class="text-sm text-foreground">{line()}</Text>}
                  </Each>
                  <If when={item().depends_on.length > 0}>
                    <Text class="text-xs text-muted-foreground">
                      {"Depends on " + item().depends_on.join(", ")}
                    </Text>
                  </If>
                </View>
              )}
            </If>
          ),
          references: (
            <If
              when={handoff.assignment()}
              else={
                <Text class="text-xs text-muted-foreground">
                  No saved Worker references are available.
                </Text>
              }
            >
              {(item) => (
                <>
                  <SpecificationDocuments
                    revision={item().specification_revision}
                    scope={{ mission_id: props.target.mission, projects: props.projects }}
                    references={item().references}
                    failed={false}
                    onOpenDocument={props.onOpenDocument}
                    referenceNamespace={"worker-handoff:" + props.target.attempt}
                  />
                  <If when={!item().references.length}>
                    <Text class="text-xs text-muted-foreground">
                      No additional references were saved for this attempt.
                    </Text>
                  </If>
                </>
              )}
            </If>
          ),
        }}
        checkpoint={
          <>
            <ChangesCard
              id={"worker-changes:" + props.target.attempt}
              projects={changes()}
              incomplete={
                !!git.error() ||
                git.current()?.incomplete ||
                git.current()?.projects.some((project) => project.incomplete)
              }
              onOpenDocument={props.onOpenDocument}
            />
            <If
              when={
                status() ||
                chat.canResume() ||
                helpAvailable() ||
                chat.data()?.user_control?.help_requested
              }
            >
              <View class="flex-row flex-wrap items-center gap-2">
                <If when={status()}>
                  <Text class="text-xs text-muted-foreground" accessibilityLiveRegion="polite">
                    {status()}
                  </Text>
                </If>
                <If when={chat.canResume()}>
                  <ActionButton
                    label="Resume Worker"
                    variant="secondary"
                    size="compact"
                    onPress={() => void chat.control("resume")}
                  />
                </If>
                <If when={helpAvailable()}>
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
            </If>
          </>
        }
        introduction={
          <WorkerHandoff
            target={props.target}
            projects={props.projects}
            handoff={handoff}
            onOpenDocument={props.onOpenDocument}
          />
        }
        showComposer={
          stoppable() ||
          chat.showComposer() ||
          (props.current && userState() === "stopped" && !!model.current())
        }
        readOnlyModel={
          <ComposerModelPicker picker={model.picker} defaultSelection={model.current()} readOnly />
        }
        empty={
          <Text class="text-sm text-muted-foreground">
            {chat.data() ? "No messages in this attempt." : "Loading Worker chat…"}
          </Text>
        }
        composer={(contextUsage) => (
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
                <ActionButton label="Handoff and send" onPress={() => send(true)} />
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
              contextUsage={contextUsage}
              inputId={"worker-message-" + props.target.attempt}
              label="Message Worker"
              disabled={chat.pending() || !!chat.uncertain()}
              value={chat.draft()}
              action={action()}
              agentName="Worker"
              canSend={model.canSend()}
              canStop={chat.canStop()}
              onStop={() => void chat.control("stop")}
              picker={model.picker}
              defaultSelection={model.current()}
              permission={props.permission}
              onChange={chat.draft.set}
              onSend={send}
            />
          </View>
        )}
      />
    </View>
  );
}
