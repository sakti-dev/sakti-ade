import { createMotion, effect, List, signal, Text, View, windowSize, type JSX } from "nsh";
import type { PlanTurn } from "./plan-api";
import { ActionButton } from "~/shared/ui/plan-controls";
import { ExplorationCard } from "./ExplorationCard";
import { MissionProposalList } from "../mission/proposals/MissionProposalList";
import {
  useCaptainConversation,
  type CaptainScope,
  type ConversationLink,
} from "./hooks/useCaptainConversation";
import { ChatComposer } from "../chat/components/ChatComposer";
import { ChatMarkdown } from "~/domains/chat/components/ChatMarkdown";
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

function chatInset() {
  const { width } = windowSize();
  if (width <= 990) return 13;
  if (width <= 1200) return 16;
  return Math.min(42, width * 0.023);
}

export function CaptainScreen(props: {
  scope: CaptainScope;
  projectScope?: JSX.Element;
  onOpenMission: (id: string) => void;
  onConnectionChange: (connection: ConversationLink) => void;
}) {
  const entrance = createMotion({ enter: "fadeInUp", duration: 240 });
  const openExploration = signal<string | null>(null);
  const composerHeight = signal(0);
  const picker = useModelPicker();
  const { turns, draft, link, sending, notice, running, canSend, send } = useCaptainConversation(
    props.scope,
    picker.selection,
  );
  effect(() => props.onConnectionChange(link()));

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
      <View class="relative min-h-0 flex-1">
        <If when={turns().length === 0 && link() === "online"}>
          <View class="flex-1 items-center justify-center px-4">
            <Text class="text-sm text-muted-foreground">Start a conversation with Captain.</Text>
          </View>
        </If>
        <If when={turns().length > 0}>
          <List
            testID="captain-transcript"
            each={[...turns()].reverse()}
            inverted
            header={<View style={{ height: composerHeight() }} />}
            keyExtractor={(turn) => turn.request_id}
            estimatedItemSize={120}
            class="min-w-0 flex-1"
            contentStyle={{ paddingHorizontal: chatInset() }}
          >
            {(turn) => (
              <View class="w-full max-w-[890px] gap-3 self-center border-b border-border py-4">
                <View class="gap-1 rounded-xl bg-muted px-3 py-2">
                  <Text class="text-sm font-medium text-muted-foreground">You</Text>
                  <Text class="text-sm text-foreground">{turn().user_text}</Text>
                  <Each of={turn().project_scope} key={(project) => project.project_id}>
                    {(project) => (
                      <Text class="text-xs text-muted-foreground">
                        {`${project().name} · ${project().commit ?? "Revision not resolved"}`}
                      </Text>
                    )}
                  </Each>
                </View>
                <View class="gap-1">
                  <Text class="text-sm font-medium text-muted-foreground">Captain</Text>
                  <If when={!!turn().assistant_text}>
                    <ChatMarkdown
                      markdown={turn().assistant_text}
                      streaming={turn().status === "running"}
                    />
                  </If>
                  <If when={!!turn().error_code}>
                    <Text class="text-sm text-destructive">{failureText(turn())}</Text>
                  </If>
                  <If when={turn().status === "completed"}>
                    <MissionProposalList
                      originRequestId={turn().request_id}
                      onOpenMission={props.onOpenMission}
                    />
                  </If>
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
                </View>
              </View>
            )}
          </List>
        </If>
        <View
          testID="captain-composer-dock"
          class="absolute inset-x-0 bottom-0 pb-[15px] pt-[6px]"
          style={{ paddingHorizontal: chatInset(), pointerEvents: "box-none" }}
          onLayout={({ bounds }) => composerHeight.set(bounds.size.height)}
        >
          <View
            class="w-full max-w-[890px] gap-2 self-center"
            style={{ pointerEvents: "box-none" }}
          >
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
        </View>
      </View>
    </View>
  );
}
