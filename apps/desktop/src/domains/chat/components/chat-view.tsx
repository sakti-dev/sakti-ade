import { createSignal, For } from "solid-js";

import { sendMessage, thread } from "../stores/chat-store";
import type { ChatMessage } from "../stores/chat-store";

const UserMessage = (props: { message: ChatMessage }) => (
  <div class="chat-msg-user">{props.message.content}</div>
);

const AgentMessage = (props: { message: ChatMessage }) => (
  <div class="chat-msg-agent">
    <div class="chat-agent-prose">{props.message.content}</div>
  </div>
);

const MessageList = () => (
  <div aria-label="Chat" class="chat-scroll" role="log">
    <div class="chat-thread">
      <For each={thread()}>
        {(message) =>
          message.role === "user" ? (
            <UserMessage message={message} />
          ) : (
            <AgentMessage message={message} />
          )
        }
      </For>
    </div>
  </div>
);

const Composer = () => {
  const [draft, setDraft] = createSignal("");

  const canSend = () => draft().trim().length > 0;

  const submit = () => {
    if (!canSend()) {
      return;
    }
    sendMessage(draft());
    setDraft("");
  };

  const handleKeyDown = (event: KeyboardEvent): void => {
    if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
      event.preventDefault();
      submit();
    }
  };

  return (
    <div class="chat-composer-wrap">
      <div class="chat-composer-box">
        <textarea
          aria-label="Chat input"
          class="chat-composer-input"
          onInput={(event) => setDraft(event.currentTarget.value)}
          onKeyDown={handleKeyDown}
          placeholder="Ask anything, @ to mention files, / for commands"
          rows="1"
          value={draft()}
        />
        <div class="chat-composer-bar">
          <button aria-label="Attach" class="chat-composer-attach" title="Attach" type="button">
            +
          </button>
          <button
            aria-label="Send message"
            class="chat-send"
            disabled={!canSend()}
            onClick={submit}
            title="Send (⌘↵)"
            type="button"
          >
            ↑
          </button>
        </div>
      </div>
    </div>
  );
};

export const ChatView = () => (
  <div class="chat-view">
    <MessageList />
    <Composer />
  </div>
);
