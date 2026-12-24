import { View, type JSX } from "nsh";
import type { ContextSession } from "~/domains/context/ContextPane";
import type { ExploreRun } from "~/contracts/chat";
import type { MissionTurn } from "~/contracts/specify";
import { ChatTurn } from "~/domains/chat/components/ChatTurn";
import { ChatWindow } from "~/domains/chat/components/ChatWindow";
import { useChatStream } from "~/domains/chat/useChatStream";
import { pendingApprovalIds } from "~/domains/chat/stream-wire";
import { ExploreRunTabs } from "~/domains/chat/components/ExploreRunTabs";
import { TransitionCard } from "~/domains/chat/components/TransitionCard";
import { ActionButton } from "~/shared/ui/plan-controls";

export type ConversationTurn = Pick<
  MissionTurn,
  "turn_id" | "origin" | "user_text" | "assistant_text" | "status" | "activity"
> & { error_code: string | null; selection?: MissionTurn["selection"] };

const recovery: Record<string, string> = {
  host_interrupted: "The Host stopped before the turn finished. Partial text was kept.",
  user_cancelled: "You cancelled this turn. Partial text was kept.",
  harness_unavailable: "This runtime is unavailable. Choose an available agent for a new turn.",
  harness_auth_required: "Sign in to the selected runtime before sending another message.",
  harness_timeout: "The runtime timed out. Review the partial reply before trying again.",
  index_unavailable: "Could not index the project. Check the checkout and try again.",
  harness_failed: "The runtime stopped before it finished. The message was not resent.",
  reply_too_large: "The reply reached the output limit.",
  unsupported_configuration: "Choose a model and options supported by this runtime.",
  policy_unsupported: "This runtime cannot enforce read-only, no-tools execution.",
};

export function SpecifyConversation(props: {
  turns: readonly ConversationTurn[];
  conversationId?: string;
  kickoffAttemptId?: string;
  retry?: () => void;
  retryLabel?: string;
  retryBusy?: boolean;
  specificationTurnId?: string;
  specificationCard?: JSX.Element;
  orchestrationTurnId?: string;
  orchestrationCard?: JSX.Element;
  checkpoint?: JSX.Element;
  proposalDocuments?: JSX.Element;
  composer?: (contextUsage: JSX.Element | undefined, approvalPending: () => boolean) => JSX.Element;
  showComposer: boolean;
  readOnlyModel?: JSX.Element;
  onOpenExplore?: (run: () => ExploreRun) => void;
  context?: ContextSession;
}) {
  const stream = useChatStream(() =>
    props.conversationId ? { scope: "specify", id: props.conversationId } : undefined,
  );
  function framesFor(turn: ConversationTurn) {
    // The approval row uses the conversation ID for cancellation and replay.
    // The Host journals the Leader's kickoff under its actual attempt ID.
    const frames = stream();
    if (turn.origin === "approval" && props.kickoffAttemptId) {
      return frames.get(props.kickoffAttemptId) ?? frames.get(turn.turn_id);
    }
    return frames.get(turn.turn_id);
  }
  const approvalPending = () => {
    const active = props.turns.find((turn) => turn.status === "running");
    return !!active && pendingApprovalIds(framesFor(active)).length > 0;
  };
  const renderChat = (openRun: (run: ExploreRun) => void) => (
    <ChatWindow
      turns={props.turns}
      keyOf={(turn) => turn.turn_id}
      transcriptId="mission-transcript"
      composerId="mission-composer-dock"
      label="Mission conversation"
      showComposer={props.showComposer}
      readOnlyModel={props.readOnlyModel}
      checkpoint={props.checkpoint}
      composer={(contextUsage) => props.composer?.(contextUsage, approvalPending)}
      context={props.context}

      renderTurn={(turn) => (
        <ChatTurn
          onOpenExplore={openRun}
          turn={{
            id: turn().turn_id,
            author: "Leader",
            userText: turn().origin === "approval" ? null : turn().user_text,
            reply: turn().assistant_text,
            activity: turn().activity,
            stream: framesFor(turn()),
            status: turn().status,
            error: turn().error_code
              ? (recovery[turn().error_code ?? ""] ?? "Leader could not finish this turn.")
              : undefined,
          }}
          opening={
            <If when={turn().origin === "approval"}>
              <TransitionCard title="Proposal approved" marker="✓" description={turn().user_text}>
                {props.proposalDocuments}
              </TransitionCard>
            </If>
          }
          afterReply={
            <>
              <If when={turn().turn_id === props.specificationTurnId}>{props.specificationCard}</If>
              <If when={turn().turn_id === props.orchestrationTurnId}>{props.orchestrationCard}</If>
              <If when={turn().origin === "approval" && props.retry}>
                <View class="items-start">
                  <ActionButton
                    variant="secondary"
                    label={props.retryLabel ?? "Retry Leader turn"}
                    disabled={props.retryBusy}
                    onPress={() => props.retry?.()}
                  />
                </View>
              </If>
            </>
          }
        />
      )}
    />
  );

  if (props.onOpenExplore) {
    return renderChat((opened) => {
      props.onOpenExplore?.(() => {
        for (const turn of props.turns) {
          for (const call of turn.activity?.calls ?? []) {
            if (call.explore_run?.id === opened.id) return call.explore_run;
          }
        }
        return opened;
      });
    });
  }
  return (
    <ExploreRunTabs
      parentLabel="Chat"
      assignedBy="Leader"
      activities={props.turns.map((turn) => turn.activity)}
      renderParent={renderChat}
    />
  );
}
