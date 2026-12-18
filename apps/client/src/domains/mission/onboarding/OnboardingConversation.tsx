import { Text, View } from "nsh";
import { ChatComposer } from "~/domains/chat/components/ChatComposer";
import { ChatTurn } from "~/domains/chat/components/ChatTurn";
import { ChatWindow } from "~/domains/chat/components/ChatWindow";
import { ChatMarkdown } from "~/domains/chat/components/ChatMarkdown";
import { TransitionCard } from "~/domains/chat/components/TransitionCard";
import { useProjectOnboarding } from "~/domains/project/hooks/useProjectOnboarding";
import { ActionButton } from "~/shared/ui/plan-controls";

export function OnboardingConversation(props: { missionId: string; onChanged?: () => void }) {
  const { current, busy, issue, text, session, preflight, refresh, submit, start, send } =
    useProjectOnboarding({ missionId: props.missionId });
  const turns = () =>
    (session()?.history ?? []).map((entry, index, history) => ({
      ...entry,
      id: String(index),
      // The Host creates the first exchange when onboarding starts.
      kickoff: index === 0,
      status:
        index === history.length - 1 && session()?.state === "running"
          ? ("running" as const)
          : ("completed" as const),
    }));

  return (
    <ChatWindow
      turns={turns()}
      keyOf={(turn) => turn.id}
      transcriptId="onboarding-transcript"
      composerId="onboarding-composer-dock"
      label="Project Onboarding conversation"
      showComposer={!!session() && session()?.state !== "done"}
      renderTurn={(turn) => (
        <ChatTurn
          turn={{
            id: turn().id,
            userText: turn().kickoff ? null : turn().user,
            author: "Onboarding agent",
            reply: turn().assistant,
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
                    {(entry) => <Text class="font-mono text-xs text-foreground">{entry()}</Text>}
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
          <If when={session()?.state === "ready" ? session() : null}>
            {(run) => (
              <TransitionCard
                title="Onboarding Ready"
                description="Complete saves and commits any reviewed setup still pending."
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
              >
                <If when={run().workflow_summary}>
                  <Text class="text-xs font-semibold text-foreground">
                    Required workflow skills
                  </Text>
                  <ChatMarkdown markdown={run().workflow_summary ?? ""} streaming={false} />
                </If>
                <If when={run().draft?.agents_md}>
                  <Text class="text-xs font-semibold text-foreground">AGENTS.md</Text>
                  <ChatMarkdown markdown={run().draft?.agents_md ?? ""} streaming={false} />
                </If>
                <If when={run().draft?.config}>
                  <Text class="text-xs font-semibold text-foreground">.agents/sakti.json</Text>
                  <Text class="font-mono text-xs text-foreground">
                    {JSON.stringify(run().draft?.config, null, 2)}
                  </Text>
                </If>
              </TransitionCard>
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
      composer={() => (
        <View class="gap-2">
          <If when={issue() || session()?.notice}>
            <Text class="text-sm text-destructive">{issue() || session()?.notice}</Text>
          </If>
          <ChatComposer
            inputId="onboarding-message"
            label="Message Onboarding agent"
            value={text()}
            disabled={busy() || session()?.state === "running"}
            canSend={!busy() && session()?.state !== "running" && !!text().trim()}
            onChange={text.set}
            onSend={send}
          />
        </View>
      )}
    />
  );
}
