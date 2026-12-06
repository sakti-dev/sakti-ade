/**
 * Mock ACP harness used by the ticket-02 tracer: a JSON-RPC stdio subprocess
 * that speaks the subset of the ACP protocol the runtime consumes. Requests
 * and notifications are newline-delimited JSON on stdin/stdout. This file is
 * bundled by `vp pack` into `dist/` and spawned as a plain Node subprocess,
 * so it must stay free of imports.
 */

const SESSION_ID = "mock-session-1";

const send = (message: unknown): void => {
  process.stdout.write(`${JSON.stringify(message)}\n`);
};

interface JsonRpcMessage {
  id?: number;
  method?: string;
  params?: {
    cwd?: string;
    sessionId?: string;
    prompt?: { type: string; text?: string }[];
  };
  result?: unknown;
}

let activeSessionId = SESSION_ID;

const pendingResponses = new Map<number, (result: unknown) => void>();
let nextOutboundId = 1000;

const sendRequest = (method: string, params: unknown): Promise<unknown> =>
  new Promise((resolve) => {
    const id = nextOutboundId++;
    pendingResponses.set(id, resolve);
    send({ jsonrpc: "2.0", id, method, params });
  });

const emitAgentText = (text: string): void => {
  send({
    jsonrpc: "2.0",
    method: "session/update",
    params: {
      sessionId: SESSION_ID,
      update: {
        sessionUpdate: "agent_message_chunk",
        content: { type: "text", text },
      },
    },
  });
};

const emitToolCall = (
  toolCallId: string,
  title: string,
  status: string
): void => {
  send({
    jsonrpc: "2.0",
    method: "session/update",
    params: {
      sessionId: SESSION_ID,
      update: {
        sessionUpdate: "tool_call",
        toolCallId,
        title,
        kind: "read",
        status,
      },
    },
  });
};

const respondPrompt = async (
  requestId: number,
  promptText: string
): Promise<void> => {
  if (promptText.includes("multi_step")) {
    send({
      jsonrpc: "2.0",
      method: "session/update",
      params: {
        sessionId: SESSION_ID,
        update: {
          sessionUpdate: "agent_thought_chunk",
          content: { type: "text", text: "Planning tool calls." },
        },
      },
    });
    emitAgentText("Sure, running tools.");
    emitToolCall("tool-a", "Reading a.ts", "pending");
    emitToolCall("tool-a", "Reading a.ts", "completed");
    emitAgentText("First check passed.");
    emitToolCall("tool-b", "Reading b.ts", "pending");
    emitToolCall("tool-b", "Reading b.ts", "completed");
    emitAgentText("Final summary.");
    send({
      jsonrpc: "2.0",
      id: requestId,
      result: { stopReason: "end_turn" },
    });
    return;
  }

  if (promptText.includes("needs_permission")) {
    emitToolCall("tool-perm-1", "Running ls", "pending");
    await sendRequest("session/request_permission", {
      sessionId: SESSION_ID,
      toolCall: { toolCallId: "tool-perm-1" },
      options: [
        { optionId: "allow_once", name: "Allow once", kind: "allow_once" },
        {
          optionId: "allow_always",
          name: "Allow always",
          kind: "allow_always",
        },
        { optionId: "reject_once", name: "Reject once", kind: "reject_once" },
      ],
    });
    emitToolCall("tool-perm-1", "Running ls", "completed");
    emitAgentText("Approved and done");
    send({
      jsonrpc: "2.0",
      id: requestId,
      result: { stopReason: "end_turn" },
    });
    return;
  }

  // Stream a few small text deltas so the buffered flush path is exercised.
  emitAgentText("Echo: ");
  emitAgentText(promptText);
  // Tool calls flush immediately, never buffered.
  emitToolCall("tool-1", `read ${promptText.length} chars`, "pending");
  emitToolCall("tool-1", `read ${promptText.length} chars`, "completed");
  send({
    jsonrpc: "2.0",
    id: requestId,
    result: { stopReason: "end_turn" },
  });
};

const handle = (message: JsonRpcMessage): void => {
  const { id, method, params, result } = message;
  if (method === undefined && id !== undefined) {
    const resolver = pendingResponses.get(id);
    if (resolver !== undefined) {
      pendingResponses.delete(id);
      resolver(result);
    }
    return;
  }
  switch (method) {
    case "initialize": {
      send({
        jsonrpc: "2.0",
        id,
        result: {
          protocolVersion: 1,
          authMethod: "none",
          agentCapabilities: {
            loadSession: true,
            sessionCapabilities: { list: {} },
          },
        },
      });
      return;
    }
    case "session/new": {
      activeSessionId = SESSION_ID;
      send({ jsonrpc: "2.0", id, result: { sessionId: activeSessionId } });
      return;
    }
    case "session/list": {
      send({
        jsonrpc: "2.0",
        id,
        result: {
          sessions: [{ sessionId: "moved-session", cwd: "/moved/cwd" }],
        },
      });
      return;
    }
    case "session/load": {
      const targetId = params?.sessionId ?? SESSION_ID;
      if (targetId === "missing-session") {
        send({
          jsonrpc: "2.0",
          id,
          error: { code: -32602, message: "Session not found" },
        });
        return;
      }
      if (targetId === "moved-session" && params?.cwd !== "/moved/cwd") {
        send({
          jsonrpc: "2.0",
          id,
          error: { code: -32602, message: "Session cwd mismatch" },
        });
        return;
      }
      activeSessionId = targetId;
      // Simulate vibe-acp replaying prior session chunks during session/load.
      emitAgentText("REPLAYED_OLD_TEXT ");
      emitToolCall("replayed-tool", "Old tool call", "completed");
      send({ jsonrpc: "2.0", id, result: {} });
      return;
    }
    case "session/prompt": {
      const text = (params?.prompt ?? [])
        .filter((block) => block.type === "text")
        .map((block) => block.text ?? "")
        .join(" ");
      void respondPrompt(id ?? 0, text);
      return;
    }
    case "session/cancel": {
      send({ jsonrpc: "2.0", id, result: { stopReason: "cancelled" } });
      return;
    }
    default: {
      if (id !== undefined) {
        send({
          jsonrpc: "2.0",
          id,
          error: { code: -32601, message: `unknown method: ${String(method)}` },
        });
      }
    }
  }
};

import readline from "node:readline";

const rl = readline.createInterface({ input: process.stdin });
rl.on("line", (line) => {
  const trimmed = line.trim();
  if (trimmed.length === 0) {
    return;
  }
  try {
    handle(JSON.parse(trimmed) as JsonRpcMessage);
  } catch {
    send({
      jsonrpc: "2.0",
      id: null,
      error: { code: -32700, message: "parse error" },
    });
  }
});
