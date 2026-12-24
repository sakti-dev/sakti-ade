import type { PermissionControl } from "~/domains/chat/permission-control";
import { cleanup, computed, createMotion, effect, Text, View, type JSX } from "nsh";
import type { PlanTurn } from "./plan-api";
import { MissionProposalCard } from "~/domains/mission/proposals/MissionProposalCard";
import type { useCaptainConversation } from "./hooks/useCaptainConversation";
import { ChatComposer } from "../chat/components/ChatComposer";
import { ChatTurn } from "~/domains/chat/components/ChatTurn";
import { ChatWindow } from "~/domains/chat/components/ChatWindow";
import { ExploreRunTabs } from "~/domains/chat/components/ExploreRunTabs";
import { useChatStream } from "~/domains/chat/useChatStream";
import { pendingApprovalIds } from "~/domains/chat/stream-wire";
import { useCaptainProposals } from "./hooks/useCaptainProposals";
import type { useModelPicker } from "~/domains/agents/useModelPicker";
import { ActionButton } from "~/shared/ui/plan-controls";

const turnFeedback = {
  harness_unavailable:
    "The selected runtime is unavailable. Check Providers or choose another model.",
  harness_auth_required:
    "The selected runtime needs authentication. Check Providers before sending again.",
  index_unavailable: "Could not index the project. Check the checkout and try again.",
  harness_failed: "The runtime couldn’t finish the reply. You can send a new message.",
  harness_timeout: "The runtime took too long. You can send a new message.",
  reply_too_large: "The reply exceeded the limit. Try asking a narrower question.",
  project_unavailable: "A selected Project is unavailable.",
  host_interrupted: "The reply was interrupted. You can send a new message.",
} as const;

function failureText(turn: PlanTurn) {
  if (turn.error_code === "project_unavailable") {
    const project = turn.project_scope.find((entry) => entry.project_id === turn.error_project_id);
    return `${project?.name ?? "A selected Project"} is unavailable. Restore the checkout or change your selection and send again.`;
  }
  return turn.error_code ? turnFeedback[turn.error_code] : "";
}

export function CaptainScreen(props: {
  conversation: ReturnType<typeof useCaptainConversation>;
  picker: ReturnType<typeof useModelPicker>;
  projectScope?: JSX.Element;
  permission?: PermissionControl;
  onboardingCard?: JSX.Element;
  settingsOpen?: boolean;
  onOpenMission: (id: string) => void;
}) {
  const entrance = createMotion({ enter: "fadeInUp", duration: 240 });
  const picker = props.picker;
  const {
    turns,
    draft,
    link,
    sending,
    notice,
    running,
    canSend,
    canQueue,
    canStop,
    stop,
    canRetryIndex,
    send,
    defaultSelection,
    refresh,
  } = props.conversation;
  const defaultRuntime = computed(() => defaultSelection()?.configuration.agent_id);
  const availableDefault = () => {
    const agentId = defaultRuntime();
    return !picker.failed() &&
      picker
        .agents()
        .some((agent) => agent.agent_id === agentId && agent.availability === "available")
      ? defaultSelection()
      : null;
  };
  effect(() => {
    if (props.settingsOpen || !defaultRuntime()) return;
    const timer = setTimeout(() => void picker.load(), 0);
    cleanup(() => clearTimeout(timer));
  });
  let visitedSettings = false;
  effect(() => {
    if (props.settingsOpen) visitedSettings = true;
    else if (visitedSettings) {
      visitedSettings = false;
      void refresh();
    }
  });
  const proposalFor = useCaptainProposals(() => !!turns().length && link() === "online");
  const stream = useChatStream(() =>
    turns().length ? { scope: "plan", id: "captain" } : undefined,
  );

  return (
    <View
      class="flex-1 bg-background pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)]"
      style={entrance.style}
    >
      <ExploreRunTabs
        parentLabel="Captain"
        activities={turns().map((turn) => turn.activity)}
        renderParent={(openRun, openDocument) => (
          <ChatWindow
            turns={turns()}
            keyOf={(turn) => turn.request_id}
            transcriptId="captain-transcript"
            composerId="captain-composer-dock"
            label="Captain conversation"
            context={{
              title: "Captain",
              turns: turns().map((turn) => ({
                id: turn.request_id,
                continuationIds: turn.runtime_operation_id
                  ? [turn.runtime_operation_id]
                  : undefined,
                userText: turn.user_text,
                reply: turn.assistant_text,
                activity: turn.activity,
                status: turn.status,
                selection: turn.agent_selection,
              })),
            }}
            showComposer
            empty={
              <If when={link() === "online"}>
                <Text class="text-sm text-muted-foreground">
                  Start a conversation with Captain.
                </Text>
              </If>
            }
            renderTurn={(turn) => (
              <ChatTurn
                onOpenExplore={openRun}
                turn={{
                  id: turn().request_id,
                  author: "Captain",
                  userText: turn().user_text,
                  reply: turn().assistant_text,
                  activity: turn().activity,
                  stream: stream().get(turn().request_id),
                  status: turn().status,
                  error: failureText(turn()),
                }}
                provenance={
                  <Each of={turn().project_scope} key={(project) => project.project_id}>
                    {(project) => (
                      <Text class="text-xs text-muted-foreground">
                        {`${project().name} · ${project().commit ?? "Revision not resolved"}`}
                      </Text>
                    )}
                  </Each>
                }
                afterReply={
                  <>
                    <If when={canRetryIndex(turn())}>
                      <View class="items-start">
                        <ActionButton
                          label="Retry message"
                          variant="secondary"
                          onPress={() => void send(turn())}
                        />
                      </View>
                    </If>
                    <If when={proposalFor(turn().request_id)}>
                      {(proposal) => (
                        <Each of={[proposal().proposal_id]} key={(id) => id}>
                          {() => (
                            <MissionProposalCard
                              initial={proposal()}
                              compact
                              permissionMode={props.permission?.mode}
                              onOpenDocument={openDocument}
                              onOpenMission={props.onOpenMission}
                            />
                          )}
                        </Each>
                      )}
                    </If>
                  </>
                }
              />
            )}
            composer={(contextUsage) => (
              <View class="gap-2">
                <If when={running() || sending()}>
                  <Text class="text-sm text-muted-foreground">
                    {sending() ? "Sending…" : "Waiting for Plan…"}
                  </Text>
                </If>
                <If when={!!notice()}>
                  <Text class="text-sm text-muted-foreground">{notice()}</Text>
                </If>
                {props.onboardingCard}
                <ChatComposer
                  contextUsage={contextUsage}
                  inputId="plan-message"
                  label="Message Captain"
                  value={draft()}
                  canSend={canSend()}
                  agentName="Captain"
                  streaming={running()}
                  approvalPending={
                    pendingApprovalIds(stream().get(turns().at(-1)?.request_id ?? "")).length > 0
                  }
                  canQueue={canQueue()}
                  canStop={canStop()}
                  onStop={() => void stop()}
                  permission={props.permission}
                  projectScope={props.projectScope}
                  picker={picker}
                  defaultSelection={availableDefault()}
                  onChange={(value) => draft.set(value)}
                  onSend={() => void send()}
                />
              </View>
            )}
          />
        )}
      />
    </View>
  );
}
