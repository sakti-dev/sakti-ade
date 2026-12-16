import type { ChatActivity, ChatStatus } from "~/contracts/chat";

export type { ChatActivity, ChatToolActivity } from "~/contracts/chat";

export interface ChatTurnModel {
  id: string;
  author: string;
  userText: string | null;
  reply: string;
  status: ChatStatus;
  error?: string;
  activity?: ChatActivity;
}
