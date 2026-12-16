import { createMotion, effect, signal, Text, View, type JSX } from "nsh";
import type { PlanTurn } from "./plan-api";
import { ActionButton } from "~/shared/ui/plan-controls";
import { ExplorationCard } from "./ExplorationCard";
import { MissionProposalCard } from "~/domains/mission/proposals/MissionProposalCard";
import {
  useCaptainConversation,
  type CaptainScope,
  type ConversationLink,
} from "./hooks/useCaptainConversation";
import { ChatComposer } from "../chat/components/ChatComposer";
import { ChatTurn } from "~/domains/chat/components/ChatTurn";
import { ChatWindow } from "~/domains/chat/components/ChatWindow";
import { useCaptainProposals } from "./hooks/useCaptainProposals";
import { ComposerModelPicker } from "~/domains/agents/ComposerModelPicker";
import { useModelPicker } from "~/domains/agents/useModelPicker";

const turnFeedback = {
  harness_unavailable:
    "The selected runtime is unavailable. Check Providers or choose another model.",
  harness_auth_required:
    "The selected runtime needs authentication. Check Providers before sending again.",
  harness_failed: "The runtime couldn’t finish the reply. You can send a new message.",
  harness_timeout: "The runtime took too long. You can send a new message.",
  reply_too_large: "The reply exceeded the limit. Try asking a narrower question.",
  project_unavailable: "A selected Project is unavailable.",
  host_interrupted: "The Host stopped before the reply finished. You can send a new message.",
} as const;

function failureText(turn: PlanTurn) {
  if (turn.error_code === "project_unavailable") {
    const project = turn.project_scope.find((entry) => entry.project_id === turn.error_project_id);
    return `${project?.name ?? "A selected Project"} is unavailable. Restore the checkout or change your selection and send again.`;
  }
  return turn.error_code ? turnFeedback[turn.error_code] : "";
}

export function CaptainScreen(props: {
  scope: CaptainScope;
  projectScope?: JSX.Element;
  onOpenMission: (id: string) => void;
  onConnectionChange: (connection: ConversationLink) => void;
}) {
  const entrance = createMotion({ enter: "fadeInUp", duration: 240 });
  const openExploration = signal<string | null>(null);
  const picker = useModelPicker();
  const { turns, draft, link, sending, notice, running, canSend, send } = useCaptainConversation(
    props.scope,
    picker.selection,
  );
  effect(() => props.onConnectionChange(link()));
  const proposalFor = useCaptainProposals(() => !!turns().length && link() === "online");

  return (
    <View
      class="flex-1 bg-background pt-[env(safe-area-inset-top)] pr-[env(safe-area-inset-right)] pb-[env(safe-area-inset-bottom)] pl-[env(safe-area-inset-left)]"
      style={entrance.style}
    >
      <View
        testID="captain-header"
        class="min-h-10 justify-center border-b border-border px-4 py-1"
      >
        <Text class="text-base font-semibold text-foreground">Captain</Text>
      </View>
      <ChatWindow
        turns={turns()}
        keyOf={(turn) => turn.request_id}
        transcriptId="captain-transcript"
        composerId="captain-composer-dock"
        label="Captain conversation"
        showComposer
        empty={
          <If when={link() === "online"}>
            <Text class="text-sm text-muted-foreground">Start a conversation with Captain.</Text>
          </If>
        }
        renderTurn={(turn) => (
          <ChatTurn
            turn={{
              id: turn().request_id,
              author: "Captain",
              userText: turn().user_text,
              reply: turn().assistant_text,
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
              <If when={turn().exploration_id || proposalFor(turn().request_id)}>
                <View class="gap-2">
                  <If when={turn().exploration_id}>
                    {(id) => (
                      <View class="gap-2">
                        <View class="items-start">
                          <ActionButton
                            label={openExploration() === id() ? "Back" : "View exploration"}
                            onPress={() =>
                              openExploration.set(openExploration() === id() ? null : id())
                            }
                          />
                        </View>
                        <If when={openExploration() === id()}>
                          <ExplorationCard explorationId={id()} />
                        </If>
                      </View>
                    )}
                  </If>
                  <If when={proposalFor(turn().request_id)}>
                    {(proposal) => (
                      <Each of={[proposal().proposal_id]} key={(id) => id}>
                        {() => (
                          <MissionProposalCard
                            initial={proposal()}
                            compact
                            onOpenMission={props.onOpenMission}
                          />
                        )}
                      </Each>
                    )}
                  </If>
                </View>
              </If>
            }
          />
        )}
        composer={
          <View class="gap-2">
            <If when={running() || sending()}>
              <Text class="text-sm text-muted-foreground">
                {sending() ? "Sending…" : "Waiting for Plan…"}
              </Text>
            </If>
            <If when={!!notice()}>
              <Text class="text-sm text-muted-foreground">{notice()}</Text>
            </If>
            <ChatComposer
              inputId="plan-message"
              label="Message Captain"
              value={draft()}
              canSend={canSend()}
              projectScope={props.projectScope}
              modelPicker={<ComposerModelPicker picker={picker} />}
              onChange={(value) => draft.set(value)}
              onSend={() => void send()}
            />
          </View>
        }
      />
    </View>
  );
}
