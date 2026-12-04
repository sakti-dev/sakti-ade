import { createMemo, createSignal, flush } from "solid-js";

import { activeContextKey } from "~/domains/workspace/stores/workspace-store";

export type ChatRole = "user" | "agent";

export interface ChatMessage {
  id: string;
  role: ChatRole;
  content: string;
}

const EXAMPLE_THREAD: ChatMessage[] = [
  {
    id: "example-user-1",
    role: "user",
    content:
      "Simplify the session store so each workspace only tracks active threads without nested tab state.",
  },
  {
    id: "example-agent-1",
    role: "agent",
    content:
      "Removed the nested tab hierarchy in src/stores/session.ts. Each workspace now maps directly to its active session ID, cutting store subscriptions in half.",
  },
];

const [threadsByScope, setThreadsByScope] = createSignal<
  Record<string, ChatMessage[]>
>({});
const [nextMessageNumber, setNextMessageNumber] = createSignal(1);

const scopeKey = createMemo(() => activeContextKey());

const thread = createMemo(() => threadsByScope()[scopeKey()] ?? EXAMPLE_THREAD);

const sendMessage = (content: string): void => {
  const trimmed = content.trim();
  if (trimmed.length === 0) {
    return;
  }
  flush(() => {
    const message: ChatMessage = {
      id: `msg-${nextMessageNumber()}`,
      role: "user",
      content: trimmed,
    };
    setNextMessageNumber(nextMessageNumber() + 1);
    const key = scopeKey();
    setThreadsByScope((prev) => {
      const current = prev[key] ?? EXAMPLE_THREAD;
      return { ...prev, [key]: [...current, message] };
    });
  });
};

const resetChat = (): void => {
  flush(() => {
    setThreadsByScope({});
    setNextMessageNumber(1);
  });
};

const lastUserMessageForWorkspace = (
  workspaceId: string
): string | undefined => {
  const key = `${workspaceId}`;
  const messages = threadsByScope()[key] ?? EXAMPLE_THREAD;
  for (let i = messages.length - 1; i >= 0; i -= 1) {
    if (messages[i]?.role === "user") {
      return messages[i]?.content;
    }
  }
  return undefined;
};

export { lastUserMessageForWorkspace, resetChat, sendMessage, thread };
