import type { ChatStatus } from "~/contracts/chat";

export interface ChatTurnModel {
  id: string;
  author: string;
  userText: string | null;
  reply: string;
  status: ChatStatus;
  error?: string;
}
