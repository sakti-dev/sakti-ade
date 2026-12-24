import type { PermissionMode } from "~/contracts/permission-mode";
import { useModelPicker } from "~/domains/agents/useModelPicker";
import { ComposerModelPicker } from "~/domains/agents/ComposerModelPicker";
import { signal, Text, View } from "nsh";
import { ChatComposer } from "~/domains/chat/components/ChatComposer";
import { ChatTurn } from "~/domains/chat/components/ChatTurn";
import { ChatWindow } from "~/domains/chat/components/ChatWindow";
import { useChatStream } from "~/domains/chat/useChatStream";
import { pendingApprovalIds } from "~/domains/chat/stream-wire";
import { ChatMarkdown } from "~/domains/chat/components/ChatMarkdown";
import { TransitionCard } from "~/domains/chat/components/TransitionCard";
import { ExploreTranscript, type ChatDocument } from "~/domains/chat/components/ExploreRunTabs";
import { useProjectOnboarding } from "~/domains/project/hooks/useProjectOnboarding";
import { ChangesCard } from "~/domains/repository/changes/ChangesCard";
import { FileWorkspace, repositoryTabs } from "~/domains/repository/FileWorkspace";
import { onboardingChanges } from "~/domains/repository/mission-git/changes";
import {
  type useRepositoryFiles,
  useSelectOpenedRepositoryTab,
} from "~/domains/repository/useRepositoryFiles";
import { WorkspaceTabs } from "~/domains/workspace/WorkspaceTabs";
import { ActionButton } from "~/shared/ui/plan-controls";

export function OnboardingConversation(props: {
  missionId: string;
  files?: ReturnType<typeof useRepositoryFiles>;
  onChanged?: () => void;
}) {
  const stream = useChatStream(() => ({ scope: "onboarding", id: props.missionId }));
  const { current, busy, issue, text, session, preflight, refresh, submit, start, send } =
    useProjectOnboarding({ missionId: props.missionId });
  const tabs = signal<ChatDocument[]>([]);
  const selected = signal("chat");
  const files = props.files;
  useSelectOpenedRepositoryTab(files, selected.set);
  const fileTabs = () => (files ? repositoryTabs(files) : []);
  const isFileTab = (id: string) => files?.tabs().some((tab) => tab.id === id);
  const picker = useModelPicker(undefined, ({ agent_id }) =>
    ["pi", "codex", "mistral-vibe"].includes(agent_id),
  );
  function open(document: ChatDocument) {
    tabs.update((items) => [...items.filter((tab) => tab.id !== document.id), document]);
    selected.set(document.id);
  }
  const changes = () => onboardingChanges(session()?.changes, props.missionId);
  const confirmable = () => {
    const run = session();
    return run && (run.state === "discussing" || run.state === "failed") ? run.proposal : null;
  };
  const permission = () => {
    const run = session();
    if (!run) return undefined;
    const editable = !busy() && ["ready", "discussing", "failed"].includes(run.state);
    return {
      mode: run.permission_mode ?? "accept_edits",
      onChange: editable
        ? (mode: PermissionMode) =>
            void submit({
              action: "set_permission_mode",
              attempt: run.attempt,
              permission_mode: mode,
            })
        : undefined,
    } as const;
  };
  const turns = () =>
    (session()?.history ?? []).map((entry, index, history) => ({
      ...entry,
      id: entry.turn_id ?? String(index),
      // The Host creates the first exchange when onboarding starts.
      kickoff: index === 0,
      status:
        index === history.length - 1 && session()?.state === "failed"
          ? ("failed" as const)
          : index === history.length - 1 && session()?.state === "running"
            ? ("running" as const)
            : ("completed" as const),
    }));
  function framesFor(turn: ReturnType<typeof turns>[number]) {
    // A resumed operation stores new events under its continuation ID while
    // the transcript keeps the original exchange ID.
    const operationId = turn.continuation_ids?.at(-1) ?? turn.id;
    const activeFrames = stream().get(operationId);
    return turn.status === "failed" && !turn.assistant
      ? activeFrames?.filter(({ event }) => event.type !== "text_delta")
      : activeFrames;
  }

  return (
    <View class="min-h-0 flex-1">
      <If when={tabs().length > 0 || fileTabs().length > 0}>
        <WorkspaceTabs
          label="Onboarding tabs"
          items={[
            { id: "chat", label: "Chat", description: "Chat", closable: false },
            ...tabs().map((tab) => ({
              id: tab.id,
              label: tab.title,
              description: tab.description ?? tab.title,
            })),
            ...fileTabs(),
          ]}
          selected={selected()}
          onSelect={(id) => {
            if (isFileTab(id)) files?.selectTab(id);
            selected.set(id);
          }}
          onClose={(id) => {
            if (isFileTab(id)) files?.closeTab(id);
            else tabs.update((items) => items.filter((tab) => tab.id !== id));
            if (selected() === id) selected.set("chat");
          }}
          onEmpty={() => selected.set("chat")}
        />
      </If>
      <View class={selected() === "chat" ? "min-h-0 flex-1" : "hidden"}>
        <ChatWindow
          turns={turns()}
          keyOf={(turn) => turn.id}
          transcriptId="onboarding-transcript"
          composerId="onboarding-composer-dock"
          label="Project Onboarding conversation"
          context={{
            title: "Project Onboarding",
            turns: turns()
              .filter((turn) => turn.turn_id)
              .map((turn) => ({
                id: turn.id,
                continuationIds: turn.continuation_ids,
                userText: turn.user,
                reply: turn.assistant,
                status: turn.status,
                selection: turn.selection,
              })),
          }}
          showComposer={!!session() && session()?.state !== "done"}
          readOnlyModel={
            <ComposerModelPicker
              picker={picker}
              defaultSelection={turns().at(-1)?.selection}
              readOnly
            />
          }
          renderTurn={(turn) => (
            <ChatTurn
              onOpenExplore={(run) =>
                open({
                  id: "subagent:" + run.id,
                  title: run.title,
                  render: () => <ExploreTranscript run={run} assignedBy="Onboarding agent" />,
                })
              }
              turn={{
                id: turn().id,
                userText: turn().kickoff ? null : turn().user,
                author: "Onboarding agent",
                reply: turn().assistant,
                stream: framesFor(turn()),
                status: turn().status,
              }}
              opening={
                <If when={turn().kickoff}>
                  <TransitionCard
                    title="Onboarding started"
                    marker="✓"
                    description="The onboarding agent will review this Project and propose any missing setup."
                  />
                </If>
              }
            />
          )}
          checkpoint={
            <>
              <If when={preflight()}>
                {(status) => (
                  <If
                    when={status().changes.entries.length > 0}
                    else={
                      <TransitionCard
                        title="Start onboarding"
                        actions={
                          <ActionButton
                            label="Run onboarding"
                            disabled={busy()}
                            onPress={() => void start(false)}
                          />
                        }
                      />
                    }
                  >
                    <TransitionCard
                      title="Existing changes"
                      description="Choose whether to commit your existing changes separately before onboarding starts."
                      actions={
                        <>
                          <ActionButton
                            label="Keep changes as-is"
                            variant="secondary"
                            disabled={busy()}
                            onPress={() => void start(false)}
                          />
                          <ActionButton
                            label="Commit existing changes first"
                            disabled={busy() || !status().changes.can_commit}
                            onPress={() => void start(true)}
                          />
                        </>
                      }
                    >
                      <Each of={status().changes.entries} key={(entry) => entry}>
                        {(entry) => (
                          <Text class="font-mono text-xs text-foreground">{entry()}</Text>
                        )}
                      </Each>
                    </TransitionCard>
                  </If>
                )}
              </If>
              <If when={preflight() && issue()}>
                <Text class="text-sm text-destructive" accessibilityLiveRegion="polite">
                  {issue()}
                </Text>
              </If>
              <If when={confirmable()}>
                {(proposal) => (
                  <TransitionCard
                    title="Onboarding proposal"
                    actions={
                      <ActionButton
                        label={proposal().confirmed ? "Retry readiness check" : "Confirm setup"}
                        disabled={busy()}
                        onPress={() =>
                          void submit({ action: "confirm", proposal_id: proposal().id })
                        }
                      />
                    }
                  >
                    <ChatMarkdown markdown={proposal().summary} streaming={false} />
                    <If when={proposal().workflow_summary}>
                      {(notes) => <ChatMarkdown markdown={notes()} streaming={false} />}
                    </If>
                    <Each of={proposal().paths} key={(path) => path}>
                      {(path) => (
                        <Text class="text-xs font-mono text-muted-foreground">{path()}</Text>
                      )}
                    </Each>
                  </TransitionCard>
                )}
              </If>
              <If when={session()?.state === "ready" || session()?.state === "done"}>
                <ChangesCard
                  id={"onboarding:" + session()?.attempt}
                  projects={changes()}
                  incomplete={changes().some((project) => project.incomplete)}
                  onOpenDocument={open}
                />
              </If>
              <If when={session()?.state === "ready" ? session() : null}>
                {(run) => (
                  <>
                    <TransitionCard
                      title="Onboarding Ready"
                      description={
                        run().branch
                          ? "Complete commits and merges the reviewed setup into " +
                            run().branch +
                            "."
                          : "Complete commits and merges the reviewed setup."
                      }
                      actions={
                        <ActionButton
                          label="Complete"
                          disabled={busy()}
                          onPress={async () => {
                            if (await submit({ action: "complete", attempt: run().attempt }))
                              props.onChanged?.();
                          }}
                        />
                      }
                    />
                  </>
                )}
              </If>
              <If when={session()?.state === "done"}>
                <TransitionCard title="Project setup complete" marker="✓" />
              </If>
            </>
          }
          empty={
            <If when={!current()}>
              <Text class="text-sm text-muted-foreground">{issue() || "Checking Project…"}</Text>
              <If when={issue()}>
                <ActionButton
                  label="Check again"
                  variant="secondary"
                  onPress={() => {
                    issue.set("");
                    void refresh();
                  }}
                />
              </If>
            </If>
          }
          composer={(contextUsage) => (
            <View class="gap-2">
              <If when={issue() || session()?.notice}>
                <Text class="text-sm text-destructive" accessibilityLiveRegion="polite">
                  {issue() || session()?.notice}
                </Text>
              </If>
              <ChatComposer
                inputId="onboarding-message"
                label="Message Onboarding agent"
                picker={picker}
                defaultSelection={turns().at(-1)?.selection}
                contextUsage={contextUsage}
                value={text()}
                permission={permission()}
                agentName="Onboarding agent"
                streaming={session()?.state === "running"}
                approvalPending={
                  pendingApprovalIds(stream().get(session()?.attempt ?? "")).length > 0
                }
                canQueue={!busy() && !!text().trim()}
                canStop={!busy() && session()?.state === "running"}
                onStop={() => {
                  const active = session();
                  if (active?.state === "running")
                    void submit({ action: "stop", attempt: active.attempt });
                }}
                canSend={!busy() && session()?.state !== "running" && !!text().trim()}
                onChange={text.set}
                onSend={() => send(picker.selection() ?? turns().at(-1)?.selection)}
              />
            </View>
          )}
        />
      </View>
      {files && (
        <View class={isFileTab(selected()) ? "min-h-0 min-w-0 flex-1" : "hidden"}>
          <FileWorkspace files={files} embedded />
        </View>
      )}
      <Each of={tabs()} key={(tab) => tab.id}>
        {(tab) => (
          <View class={selected() === tab().id ? "min-h-0 flex-1" : "hidden"}>
            {tab().render()}
          </View>
        )}
      </Each>
    </View>
  );
}
