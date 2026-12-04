import {
  createContext,
  createEffect,
  onCleanup,
  type ParentComponent,
  useContext,
} from "solid-js";
import { activeContextKey } from "~/domains/workspace/stores/workspace-store";
import {
  activeSessionStore,
  connectChatRuntime,
  getDraft,
  hasMoreTurns,
  loadOlderTurns,
  resetChat,
  sendMessage,
  setDraft,
  switchWorkspace,
  workspaceStatus,
} from "./chat-store";
import type { WsClient } from "~/shared/lib/ws-client";

export interface ChatContextValue {
  sessionStore: typeof activeSessionStore;
  workspaceStatus: typeof workspaceStatus;
  hasMoreTurns: typeof hasMoreTurns;
  sendMessage: typeof sendMessage;
  switchWorkspace: typeof switchWorkspace;
  loadOlderTurns: typeof loadOlderTurns;
  getDraft: typeof getDraft;
  setDraft: typeof setDraft;
  connectRuntime: (client: WsClient, baseUrl: string, token: string) => void;
}

const ChatContext = createContext<ChatContextValue>();

export interface ChatProviderProps {
  wsClient?: WsClient;
  baseUrl?: string;
  token?: string;
}

export const ChatProvider: ParentComponent<ChatProviderProps> = (props) => {
  let activeClient: WsClient | undefined = props.wsClient;

  if (props.wsClient && props.baseUrl) {
    connectChatRuntime(props.wsClient, props.baseUrl, props.token ?? "");
  }

  const connectRuntime = (client: WsClient, baseUrl: string, token: string): void => {
    activeClient = client;
    connectChatRuntime(client, baseUrl, token);
  };

  createEffect(
    () => activeContextKey(),
    (workspaceId) => {
      void switchWorkspace(workspaceId);
    },
  );

  onCleanup(() => {
    activeClient?.disconnect();
    resetChat();
  });

  const value: ChatContextValue = {
    connectRuntime,
    getDraft,
    hasMoreTurns,
    loadOlderTurns,
    sendMessage,
    sessionStore: activeSessionStore,
    setDraft,
    switchWorkspace,
    workspaceStatus,
  };

  return <ChatContext value={value}>{props.children}</ChatContext>;
};

export const useChat = (): ChatContextValue => {
  const ctx = useContext(ChatContext);
  if (!ctx) {
    throw new Error("useChat must be used within a ChatProvider");
  }
  return ctx;
};
