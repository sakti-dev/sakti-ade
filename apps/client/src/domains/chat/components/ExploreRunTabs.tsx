import { computed, signal, Text, View, type JSX } from "nsh";
import type { ChatActivity, ExploreRun } from "~/contracts/chat";
import { WorkspaceTabs } from "~/domains/workspace/WorkspaceTabs";
import { subagentLabel } from "../parts/ExploreRunRow";
import { ChatTurn } from "./ChatTurn";
import { useChatStream } from "../useChatStream";
import { subagentTurns } from "../subagent-transcript";
import { ChatWindow } from "./ChatWindow";
import { providerDisplayName } from "~/domains/agents/ComposerModelPicker";
import { ChatContextMode } from "~/domains/context/chat-context-mode";

const parent = "parent:chat";

export type ChatDocument = {
  id: string;
  title: string;
  description?: string;
  render: () => JSX.Element;
};

type ChildTab =
  | { id: string; kind: "explore"; run: ExploreRun }
  | { id: string; kind: "document"; document: ChatDocument };

export function ExploreRunTabs(props: {
  parentLabel: string;
  assignedBy?: string;
  activities: readonly (ChatActivity | undefined)[];
  renderParent: (
    openRun: (run: ExploreRun) => void,
    openDocument: (document: ChatDocument) => void,
  ) => JSX.Element;
}) {
  const tabs = signal<ChildTab[]>([]);
  const selected = signal(parent);
  const latest = computed(() => {
    const runs = new Map<string, ExploreRun>();
    for (const activity of props.activities) {
      for (const call of activity?.calls ?? []) {
        if (call.explore_run) runs.set(call.explore_run.id, call.explore_run);
      }
    }
    return runs;
  });
  const runFor = (opened: ExploreRun) => latest().get(opened.id) ?? opened;

  function open(run: ExploreRun) {
    selectTab({ id: run.id, kind: "explore", run });
  }

  function selectTab(tab: ChildTab) {
    if (!tabs().some((item) => item.id === tab.id)) tabs.set([...tabs(), tab]);
    selected.set(tab.id);
  }

  function openDocument(document: ChatDocument) {
    selectTab({ id: "document:" + document.id, kind: "document", document });
  }

  function close(id: string) {
    if (selected() === id) selected.set(parent);
    tabs.set(tabs().filter((run) => run.id !== id));
  }

  return (
    <View class="min-h-0 flex-1">
      <If when={tabs().length > 0}>
        <WorkspaceTabs
          label={props.parentLabel + " chat tabs"}
          items={[
            {
              id: parent,
              label: props.parentLabel,
              description: props.parentLabel,
              closable: false,
            },
            ...tabs().map((tab) =>
              tab.kind === "document"
                ? {
                    id: tab.id,
                    label: tab.document.title,
                    description: "Proposal: " + tab.document.title,
                  }
                : {
                    id: tab.id,
                    label: subagentLabel(runFor(tab.run)) + " · " + runFor(tab.run).title,
                    description: subagentLabel(runFor(tab.run)) + ": " + runFor(tab.run).title,
                  },
            ),
          ]}
          selected={selected()}
          onSelect={selected.set}
          onClose={close}
          onEmpty={() => selected.set(parent)}
        />
      </If>
      <View class={selected() === parent ? "min-h-0 flex-1" : "hidden"}>
        {props.renderParent(open, openDocument)}
      </View>
      <Each of={tabs()} key={(run) => run.id}>
        {(tab) => {
          const item = tab();
          if (item.kind === "document") {
            return (
              <View class={selected() === item.id ? "min-h-0 flex-1" : "hidden"}>
                {item.document.render()}
              </View>
            );
          }
          const run = () => runFor(item.run);
          return (
            <View class={selected() === tab().id ? "min-h-0 flex-1" : "hidden"}>
              <ExploreTranscript run={run()} assignedBy={props.assignedBy ?? props.parentLabel} />
            </View>
          );
        }}
      </Each>
    </View>
  );
}

export function ExploreTranscript(props: { run: ExploreRun; assignedBy: string }) {
  const stream = useChatStream(() => ({ scope: "subagent", id: props.run.id }));
  const contextOpen = signal(false);
  const attempts = computed(() => subagentTurns(props.run, stream()));
  return (
    <ChatContextMode.Provider value={contextOpen}>
      <ChatWindow
        turns={attempts()}
        keyOf={(item) => item.id}
        transcriptId={"explore-transcript-" + props.run.id}
        label={subagentLabel(props.run) + " transcript: " + props.run.title}
        composerId={"explore-composer-" + props.run.id}
        showComposer={false}
        readOnlyModel={
          props.run.provider ? (
            <Text class="text-sm text-muted-foreground">
              {[providerDisplayName(props.run.provider), props.run.model]
                .filter(Boolean)
                .join(" · ")}
            </Text>
          ) : undefined
        }
        context={{
          title: props.run.title,
          turns: [
            {
              id: props.run.id,
              userText: props.run.task,
              reply: props.run.reply,
              status: attempts().at(-1)?.status ?? props.run.status,
              operationId: attempts().at(-1)?.frames ? attempts().at(-1)?.id : undefined,
              continuationIds: attempts().map((attempt) => attempt.id),
            },
          ],
        }}
        renderTurn={(item) => (
          <ChatTurn
            userLabel={"Assigned by " + props.assignedBy}
            turn={{
              id: item().id,
              author: subagentLabel(props.run),
              userText: item().task,
              reply: item().reply,
              stream: item().frames,
              error: item().error,
              errorDetail: item().errorDetail,
              status: item().status,
            }}
          />
        )}
      />
    </ChatContextMode.Provider>
  );
}
