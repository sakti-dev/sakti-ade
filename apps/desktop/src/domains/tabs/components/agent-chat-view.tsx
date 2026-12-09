import { FiArrowLeft, FiCpu } from "solid-icons/fi";
import { createEffect, createMemo, createSignal, onCleanup, Show } from "solid-js";

import { MessageTimeline } from "~/domains/chat/components/message-timeline";
import { createAgentSessionReader } from "~/domains/chat/stores/chat-store";
import type { Turn } from "~/domains/chat/types";

import type { AgentTabTarget } from "../stores/tabs-store";
import { activateTab, CHAT_TAB_ID } from "../stores/tabs-store";

const STEP_LABELS: Record<"specify" | "build" | "verify", string> = {
  build: "Build Phase",
  verify: "Adversarial Review",
  specify: "Specify Phase",
};

const turnMatchesStep = (turn: Turn, step: "specify" | "build" | "verify"): boolean => {
  const prompt = turn.userMessage?.content ?? "";
  switch (step) {
    case "specify": {
      return prompt.includes("You are the Specify agent");
    }
    case "build": {
      return (
        prompt.includes("You are the Build agent") || prompt.includes("repairing a failed merge")
      );
    }
    case "verify": {
      return prompt.includes("You are the Adversarial Review agent");
    }
  }
};

export interface AgentChatViewProps {
  readonly target: AgentTabTarget;
}

/** Dedicated tab chat window sourcing turns from a selected DAG agent node. */
export const AgentChatView = (props: AgentChatViewProps) => {
  const [reader, setReader] = createSignal<ReturnType<typeof createAgentSessionReader> | null>(
    null,
  );

  createEffect(
    () => props.target.workspaceId,
    (workspaceId) => {
      const instance = createAgentSessionReader(workspaceId);
      setReader(instance);
      onCleanup(() => {
        instance.dispose();
      });
    },
  );

  const visibleTurns = createMemo<Turn[]>(() => {
    const active = reader();
    if (active === null) {
      return [];
    }
    const allTurns = active.turns();
    const step = props.target.missionStep;
    if (step === undefined) {
      return allTurns;
    }
    const matched = allTurns.filter((turn) => turnMatchesStep(turn, step));
    return matched.length > 0 ? matched : allTurns;
  });

  const isLoading = createMemo(() => reader()?.loading() ?? true);

  return (
    <div class="bg-background flex h-full min-h-0 flex-col" data-testid="agent-chat-view">
      <header class="border-border bg-card/85 flex items-center justify-between gap-3 border-b px-4 py-2.5">
        <div class="flex min-w-0 items-center gap-2.5">
          <button
            class="border-border text-muted-foreground hover:bg-accent hover:text-foreground inline-flex cursor-pointer items-center gap-1 rounded-md border px-2 py-1 text-xs transition-colors"
            onClick={() => activateTab(CHAT_TAB_ID)}
            type="button"
          >
            <FiArrowLeft aria-hidden="true" size={12} />
            Chat
          </button>
          <span class="text-primary inline-flex shrink-0 items-center gap-1.5 text-xs font-semibold">
            <FiCpu aria-hidden="true" size={13} />
            <span class="text-foreground">{props.target.title}</span>
          </span>
          <Show when={props.target.missionStep}>
            {(step) => (
              <span class="border-border bg-secondary text-muted-foreground rounded border px-1.5 py-0.5 text-[10.5px]">
                {STEP_LABELS[step()]}
              </span>
            )}
          </Show>
        </div>
        <span class="text-muted-foreground truncate font-mono text-[10.5px]">
          {props.target.workspaceId}
        </span>
      </header>
      <Show
        fallback={
          <div class="text-muted-foreground flex flex-1 items-center justify-center px-6 text-xs">
            {isLoading() ? "Loading agent transcript..." : "Waiting for this agent to start."}
          </div>
        }
        when={visibleTurns().length > 0}
      >
        <MessageTimeline
          class="min-h-0 flex-1 px-6 py-7"
          sessionId={props.target.workspaceId}
          turns={visibleTurns}
        />
      </Show>
    </div>
  );
};
