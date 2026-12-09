/**
 * A single content part within a UI message.
 * Text is accumulated from streaming deltas.
 * Tool calls track their execution lifecycle.
 */
import type { NoticeGateDto } from "@sakti-code/server";

export type MessagePart = { isStreaming?: boolean } & (
  | { type: "text"; text: string }
  | {
      type: "tool_call";
      toolCallId: string;
      toolName: string;
      input: unknown;
      status: "running" | "done" | "error";
      result?: string;
      details?: unknown;
    }
  | { type: "thinking"; text: string; startedAt?: number; endedAt?: number }
  | {
      /** Durable timeline divider (e.g. `/compact` results, settled gate checkpoints). */
      type: "notice";
      tone: "info" | "warning" | "error";
      label: string;
      detail?: string;
      gate?: NoticeGateDto;
    }
  | {
      type: "om_marker";
      cycleId: string;
      operationType: "observation" | "reflection" | "buffering";
      status:
        | "loading"
        | "complete"
        | "failed"
        | "buffering"
        | "buffering-complete"
        | "buffering-failed"
        | "activated"
        | "disconnected";
      durationMs?: number;
      tokensProcessed?: number;
      tokensProduced?: number;
      observations?: string;
      currentTask?: string;
      suggestedResponse?: string;
      error?: string;
    }
);

/**
 * Frontend representation of a chat message.
 * Built from AgentHarnessEvents during streaming,
 * or from AgentMessage[] on initial REST load.
 */
export interface UIMessage {
  content: string;
  error?: string;
  id: string;
  isStreaming: boolean;
  parts: MessagePart[];
  role: "user" | "assistant" | "system";
  timestamp: number;
  usage?: {
    cost: number;
    input: number;
    output: number;
    /** Tokens spent on hidden reasoning (subset of `output`). Optional. */
    reasoningTokens?: number;
  };
}

/**
 * Streaming state for a session.
 */
export interface StreamState {
  currentMessageId: string | null;
  currentToolName: string | null;
  phase: "idle" | "thinking" | "writing" | "tool_running" | "error";
  startedAt: number;
  tokenCount: number;
}

export interface TurnTiming {
  endedAt: number | null;
  startedAt: number;
}

/**
 * A single turn in the chat — the primary unit of the session store.
 * Created when a user message arrives, accumulates assistant messages
 * as the agent loop iterates, and is finalized when the turn ends.
 *
 * Live turns (during a run) have `turnId: null`. Loaded turns (from REST
 * `/chat`) have the server-assigned turn ID and support lazy intermediate
 * loading via `intermediateCount` / `intermediatesLoaded`.
 */
export interface Turn {
  endedAt: number | null;
  error: string | null;
  id: string;
  interrupted?: boolean;
  /** Intermediate assistant messages (thinking, tool calls, text). */
  intermediates: UIMessage[];
  /** Count of intermediate entries on the server (for the collapse badge). */
  intermediateCount: number;
  /** Whether intermediates have been loaded into `intermediates`. */
  intermediatesLoaded: boolean;
  /** UIMessage ids of loaded intermediates (for eviction). */
  loadedMessageIds: string[];
  /** The final assistant response. Null until first message arrives. */
  summary: UIMessage | null;
  /** Server turn ID — null for live turns, non-null for REST-loaded turns. */
  turnId: string | null;
  startedAt: number | null;
  userMessage: UIMessage | null;
  working: boolean;
}

export interface OmWindowState {
  messages: { tokens: number; threshold: number };
  observations: { tokens: number; threshold: number };
}

/**
 * Transient retry state shown in the banner while the server retries a failed
 * turn. Set by `auto_retry_start`, cleared by `auto_retry_end`. `null` when no
 * retry is in progress (the common case).
 */
export interface RetryState {
  // 1-based retry attempt number (first retry = 1).
  attempt: number;
  // Computed backoff delay before the retry runs.
  delayMs: number;
  // The error text from the failed turn.
  errorMessage: string;
  // Configured max attempts, for "attempt N of M".
  maxAttempts: number;
}

export const idleStreamState: StreamState = {
  phase: "idle",
  startedAt: 0,
  tokenCount: 0,
  currentMessageId: null,
  currentToolName: null,
};
