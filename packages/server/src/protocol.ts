/**
 * Wire protocol shared between the Effect v4 runtime (Electron Main) and the
 * SolidJS renderer. Frames travel over the WebSocket connection; the HTTP
 * side only serves paginated history reads.
 */

export type WorkspaceStatus =
  | "idle"
  | "streaming"
  | "interrupted"
  | "needs_approval";

export interface ChatSendCommand {
  readonly type: "chat.send";
  readonly workspaceId: string;
  readonly text: string;
}

export interface ChatCancelCommand {
  readonly type: "chat.cancel";
  readonly workspaceId: string;
}

export interface WorkspaceSubscribeCommand {
  readonly type: "workspace.subscribe";
  readonly workspaceId: string;
}

export interface PermissionReplyCommand {
  readonly type: "permission.reply";
  readonly permissionId: string;
  readonly optionId: string;
}

export type ClientCommand =
  | ChatSendCommand
  | ChatCancelCommand
  | WorkspaceSubscribeCommand
  | PermissionReplyCommand;

export interface TurnAckEvent {
  readonly type: "turn.ack";
  readonly workspaceId: string;
  readonly turnId: string;
  readonly seq: number;
  readonly userBlockId: string;
  readonly timestamp?: number;
}

export interface BlockPayloadText {
  readonly kind: "text";
  readonly text: string;
}

export interface BlockPayloadThinking {
  readonly kind: "thinking";
  readonly text: string;
}

export type AcpToolKind =
  | "read"
  | "edit"
  | "delete"
  | "move"
  | "search"
  | "execute"
  | "think"
  | "fetch"
  | "command"
  | "other";

export interface BlockPayloadToolCall {
  readonly kind: "tool_call";
  readonly toolCallId: string;
  readonly title: string;
  readonly toolKind: AcpToolKind;
  readonly status: "pending" | "completed" | "error";
  readonly toolName?: string;
  readonly rawInput?: unknown;
  readonly output?: string;
  readonly exitCode?: number;
  readonly locations?: readonly {
    readonly path: string;
    readonly line?: number;
  }[];
}

export interface BlockPayloadPermission {
  readonly kind: "permission";
  readonly toolCallId: string;
  readonly title: string;
  readonly options: readonly {
    readonly optionId: string;
    readonly label: string;
  }[];
}

export interface BlockPayloadTurnError {
  readonly kind: "turn_error";
  readonly message: string;
}

export type BlockPayload =
  | BlockPayloadText
  | BlockPayloadThinking
  | BlockPayloadToolCall
  | BlockPayloadPermission
  | BlockPayloadTurnError;

export interface AcpUpdateEvent {
  readonly type: "acp.update";
  readonly workspaceId: string;
  readonly turnId: string;
  readonly seq: number;
  readonly blockId: string;
  readonly payload: BlockPayload;
  /**
   * True when the block is complete; settled blocks are never mutated again,
   * so the renderer can stop subscribing to their granularity.
   */
  readonly settled: boolean;
}

export interface TurnEndEvent {
  readonly type: "turn.end";
  readonly workspaceId: string;
  readonly turnId: string;
  readonly seq: number;
  readonly status: "completed" | "interrupted" | "cancelled" | "error";
  readonly timestamp?: number;
}

export interface WorkspaceStatusEvent {
  readonly type: "workspace.status";
  readonly workspaceId: string;
  readonly status: WorkspaceStatus;
}

export interface PermissionRequestEvent {
  readonly type: "permission.request";
  readonly permissionId: string;
  readonly workspaceId: string;
  readonly turnId: string;
  readonly title: string;
  readonly options: readonly {
    readonly optionId: string;
    readonly label: string;
  }[];
}

export interface ServerErrorEvent {
  readonly type: "server.error";
  readonly workspaceId: string;
  readonly message: string;
}

export interface ServerReadyEvent {
  readonly type: "server.ready";
  readonly subscribedWorkspaces: readonly string[];
}

export type ServerEvent =
  | TurnAckEvent
  | AcpUpdateEvent
  | TurnEndEvent
  | WorkspaceStatusEvent
  | PermissionRequestEvent
  | ServerErrorEvent
  | ServerReadyEvent;

export interface TurnSummaryDto {
  readonly id: string;
  readonly seq: number;
  readonly status:
    | "streaming"
    | "completed"
    | "interrupted"
    | "cancelled"
    | "error";
  readonly userText: string;
  readonly createdAt: string;
  readonly completedAt: string | null;
  readonly blocks: readonly BlockDto[];
}

export interface BlockDto {
  readonly id: string;
  readonly seq: number;
  readonly kind: BlockPayload["kind"];
  readonly payload: BlockPayload;
  readonly status: "streaming" | "settled";
  readonly createdAt?: string;
  readonly updatedAt?: string;
}

export interface WorkspaceSummaryDto {
  readonly id: string;
  readonly projectId: string;
  readonly kind: "plan" | "mission";
  readonly name: string;
  readonly status: WorkspaceStatus;
  readonly nextSeq: number;
}

export const isClientCommand = (value: unknown): value is ClientCommand => {
  if (typeof value !== "object" || value === null || !("type" in value)) {
    return false;
  }
  const type = (value as { type: unknown }).type;
  return (
    type === "chat.send" ||
    type === "chat.cancel" ||
    type === "workspace.subscribe" ||
    type === "permission.reply"
  );
};
