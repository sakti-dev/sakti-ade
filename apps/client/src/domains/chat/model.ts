import type { ChatActivity, ChatStatus } from "~/contracts/chat";
import type { StreamFrame } from "./stream-wire";

export type { ChatActivity, ChatToolActivity } from "~/contracts/chat";

export interface ChatTurnModel {
  id: string;
  author: string;
  userText: string | null;
  reply: string;
  status: ChatStatus;
  error?: string;
  errorDetail?: string;
  activity?: ChatActivity;
  stream?: readonly StreamFrame[];
}
