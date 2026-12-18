import { Scroll, Text, View } from "nsh";
import { Input } from "nsh/base";
import { ChatMarkdown } from "~/domains/chat/components/ChatMarkdown";
import { TransitionCard } from "~/domains/chat/components/TransitionCard";
import { ActionButton } from "~/shared/ui/plan-controls";
import type { Project } from "./projects-api";

import { useProjectOnboarding } from "./hooks/useProjectOnboarding";

export function ProjectOnboarding(props: { project: Project; onClose: () => void }) {
  const { current, busy, issue, text, session, preflight, refresh, submit, start, send } =
    useProjectOnboarding(props.project.project_id);

  return (
    <Scroll class="min-h-0 flex-1">
      <View class="mx-auto w-full max-w-[890px] gap-4 p-5">
        <View class="flex-row items-center justify-between gap-3">
          <View class="min-w-0 shrink gap-1">
            <Text class="text-base font-semibold text-foreground">Project Onboarding</Text>
            <Text class="text-xs text-muted-foreground">{props.project.name}</Text>
          </View>
          <ActionButton
            label={session() ? "Back" : "Cancel"}
            variant="secondary"
            onPress={props.onClose}
          />
        </View>

        <If when={preflight()}>
          {(status) => (
            <View class="gap-3">
              <Text class="text-sm text-foreground">
                {status().has_agents && status().has_config
                  ? "This Project already has agent instructions and script configuration."
                  : "The Onboarding agent drafts missing instructions and scripts for you to review."}
              </Text>
              <If when={status().changes.entries.length > 0}>
                <TransitionCard title="Existing changes">
                  <View class="gap-2 p-3">
                    <Text class="text-sm text-foreground">
                      Review these paths before choosing whether to commit your changes separately
                      or keep them as-is.
                    </Text>
                    <Each of={status().changes.entries} key={(entry) => entry}>
                      {(entry) => <Text class="font-mono text-xs text-foreground">{entry()}</Text>}
                    </Each>
                    <View class="flex-row flex-wrap gap-2">
                      <ActionButton
                        label="Commit existing changes first"
                        disabled={busy() || !status().changes.can_commit}
                        onPress={() => start(true)}
                      />
                      <ActionButton
                        label="Keep changes as-is"
                        variant="secondary"
                        disabled={busy()}
                        onPress={() => start(false)}
                      />
                    </View>
                  </View>
                </TransitionCard>
              </If>
              <If when={status().changes.entries.length === 0}>
                <View class="flex-row">
                  <ActionButton
                    label="Run onboarding"
                    disabled={busy()}
                    onPress={() => start(false)}
                  />
                </View>
              </If>
            </View>
          )}
        </If>

        <If when={session()}>
          {(run) => (
            <>
              <Each of={run().history} key={(_, index) => index}>
                {(turn) => (
                  <View class="gap-2 rounded-md border border-border p-3">
                    <Text class="text-xs font-semibold text-muted-foreground">You</Text>
                    <Text class="text-sm text-foreground">{turn().user}</Text>
                    <If when={turn().assistant}>
                      <Text class="text-xs font-semibold text-muted-foreground">
                        Onboarding agent
                      </Text>
                      <ChatMarkdown markdown={turn().assistant} streaming={false} />
                    </If>
                  </View>
                )}
              </Each>
              <If when={run().state === "running"}>
                <Text class="text-sm text-muted-foreground">Onboarding agent is working…</Text>
              </If>
              <If when={run().notice}>
                <Text class="text-sm text-destructive">{run().notice}</Text>
              </If>
              <If when={run().state === "ready"}>
                <TransitionCard title="Onboarding Ready">
                  <View class="gap-3 p-3">
                    <If when={run().workflow_summary}>
                      <Text class="text-xs font-semibold text-foreground">
                        Required workflow skills
                      </Text>
                      <ChatMarkdown markdown={run().workflow_summary ?? ""} streaming={false} />
                    </If>
                    <If when={run().draft?.agents_md}>
                      <Text class="text-xs font-semibold text-foreground">AGENTS.md</Text>
                      <Text class="font-mono text-xs text-foreground">
                        {run().draft?.agents_md}
                      </Text>
                    </If>
                    <If when={run().draft?.config}>
                      <Text class="text-xs font-semibold text-foreground">.agents/sakti.json</Text>
                      <Text class="font-mono text-xs text-foreground">
                        {JSON.stringify(run().draft?.config, null, 2)}
                      </Text>
                    </If>
                    <Text class="text-xs text-muted-foreground">
                      Complete saves and commits any reviewed setup still pending.
                    </Text>
                    <View class="flex-row">
                      <ActionButton
                        label="Complete"
                        disabled={busy()}
                        onPress={() => void submit({ action: "complete", attempt: run().attempt })}
                      />
                    </View>
                  </View>
                </TransitionCard>
              </If>
              <If when={run().state === "done"}>
                <Text class="text-sm font-semibold text-foreground">✓ Project setup complete</Text>
              </If>
              <If when={run().state !== "running" && run().state !== "done"}>
                <View class="flex-row items-center gap-2">
                  <Input
                    accessibilityLabel="Message Onboarding agent"
                    placeholder="Message Onboarding agent"
                    value={text()}
                    class="min-w-0 flex-1 rounded-md border border-input bg-background px-3 py-2 text-sm text-foreground"
                    disabled={busy()}
                    onChange={({ value }) => text.set(value)}
                    onSubmit={send}
                  />
                  <ActionButton label="Send" disabled={busy() || !text().trim()} onPress={send} />
                </View>
              </If>
            </>
          )}
        </If>
        <If when={issue()}>
          <Text class="text-sm text-destructive">{issue()}</Text>
          <If when={!current()}>
            <View class="flex-row">
              <ActionButton
                label="Check again"
                variant="secondary"
                onPress={() => {
                  issue.set("");
                  void refresh();
                }}
              />
            </View>
          </If>
        </If>
        <If when={!current() && !issue()}>
          <Text class="text-sm text-muted-foreground">Checking Project…</Text>
        </If>
      </View>
    </Scroll>
  );
}
