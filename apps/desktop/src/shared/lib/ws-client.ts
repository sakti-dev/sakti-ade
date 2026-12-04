import type { ClientCommand, ServerEvent } from "@sakti-code/server";
import { createLogger } from "./logger";

const wsLogger = createLogger({ domain: "WS", module: "ws-client" });

export type WsConnectionState = "disconnected" | "connecting" | "connected";

export interface WsClientOptions {
  baseUrl: string;
  token: string;
  WebSocketImpl?: typeof WebSocket;
  reconnectDelayMs?: number;
  maxReconnectDelayMs?: number;
}

export interface WsClient {
  connect: () => void;
  disconnect: () => void;
  send: (command: ClientCommand) => boolean;
  subscribe: (workspaceId: string) => void;
  onEvent: (listener: (event: ServerEvent) => void) => () => void;
  onStateChange: (listener: (state: WsConnectionState) => void) => () => void;
  getLastSeq: (workspaceId: string) => number;
  setLastSeq: (workspaceId: string, seq: number) => void;
  getState: () => WsConnectionState;
}

const DEFAULT_RECONNECT_DELAY_MS = 500;
const DEFAULT_MAX_RECONNECT_DELAY_MS = 10_000;

export function createWsClient(options: WsClientOptions): WsClient {
  const WS = options.WebSocketImpl ?? globalThis.WebSocket;
  const baseDelay = options.reconnectDelayMs ?? DEFAULT_RECONNECT_DELAY_MS;
  const maxDelay = options.maxReconnectDelayMs ?? DEFAULT_MAX_RECONNECT_DELAY_MS;

  let socket: WebSocket | null = null;
  let state: WsConnectionState = "disconnected";
  let activeWorkspaceId: string | null = null;
  let reconnectAttempt = 0;
  let reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  let manualClose = false;

  const lastSeqByWorkspace = new Map<string, number>();
  const eventListeners = new Set<(event: ServerEvent) => void>();
  const stateListeners = new Set<(next: WsConnectionState) => void>();

  const setState = (next: WsConnectionState): void => {
    if (state === next) {
      return;
    }
    state = next;
    for (const listener of stateListeners) {
      listener(next);
    }
  };

  const buildWsUrl = (): string => {
    const httpBase = options.baseUrl.replace(/\/$/, "");
    const wsBase = httpBase.replace(/^http/, "ws");
    const url = new URL(`${wsBase}/ws`);
    url.searchParams.set("token", options.token);
    if (activeWorkspaceId) {
      const seq = lastSeqByWorkspace.get(activeWorkspaceId);
      if (seq !== undefined && seq > 0) {
        url.searchParams.set("afterSeq", String(seq));
      }
    }
    return url.toString();
  };

  const clearReconnectTimer = (): void => {
    if (reconnectTimer !== null) {
      clearTimeout(reconnectTimer);
      reconnectTimer = null;
    }
  };

  const scheduleReconnect = (): void => {
    if (manualClose) {
      return;
    }
    clearReconnectTimer();
    const delay = Math.min(baseDelay * 2 ** reconnectAttempt, maxDelay);
    reconnectAttempt += 1;
    reconnectTimer = setTimeout(() => {
      connect();
    }, delay);
  };

  const send = (command: ClientCommand): boolean => {
    if (!socket || socket.readyState !== WS.OPEN) {
      wsLogger.warn("drop_send_not_open", { commandType: command.type });
      return false;
    }
    wsLogger.debug("send", { commandType: command.type });
    socket.send(JSON.stringify(command));
    return true;
  };

  const connect = (): void => {
    if (socket && (socket.readyState === WS.OPEN || socket.readyState === WS.CONNECTING)) {
      return;
    }
    manualClose = false;
    clearReconnectTimer();
    setState("connecting");

    const url = buildWsUrl();
    wsLogger.info("connecting", { url });
    const ws = new WS(url);
    socket = ws;

    ws.addEventListener("open", () => {
      wsLogger.info("open");
      reconnectAttempt = 0;
      setState("connected");
      if (activeWorkspaceId) {
        send({ type: "workspace.subscribe", workspaceId: activeWorkspaceId });
      }
    });

    ws.addEventListener("message", (msgEvent) => {
      try {
        const parsed = JSON.parse(String(msgEvent.data)) as ServerEvent;
        wsLogger.debug("recv", { eventType: parsed.type });
        if (
          "workspaceId" in parsed &&
          typeof parsed.workspaceId === "string" &&
          "seq" in parsed &&
          typeof parsed.seq === "number"
        ) {
          const prev = lastSeqByWorkspace.get(parsed.workspaceId) ?? 0;
          if (parsed.seq > prev) {
            lastSeqByWorkspace.set(parsed.workspaceId, parsed.seq);
          }
        }
        for (const listener of eventListeners) {
          listener(parsed);
        }
      } catch {
        // Ignore malformed frames
      }
    });

    ws.addEventListener("close", () => {
      if (socket === ws) {
        socket = null;
      }
      setState("disconnected");
      scheduleReconnect();
    });

    ws.addEventListener("error", () => {
      // 'close' event handles state transition and reconnect
    });
  };

  const disconnect = (): void => {
    manualClose = true;
    clearReconnectTimer();
    if (socket) {
      socket.close();
      socket = null;
    }
    setState("disconnected");
  };

  const subscribe = (workspaceId: string): void => {
    activeWorkspaceId = workspaceId;
    send({ type: "workspace.subscribe", workspaceId });
  };

  return {
    connect,
    disconnect,
    send,
    subscribe,
    onEvent(listener) {
      eventListeners.add(listener);
      return () => {
        eventListeners.delete(listener);
      };
    },
    onStateChange(listener) {
      stateListeners.add(listener);
      return () => {
        stateListeners.delete(listener);
      };
    },
    getLastSeq(workspaceId) {
      return lastSeqByWorkspace.get(workspaceId) ?? 0;
    },
    setLastSeq(workspaceId, seq) {
      const prev = lastSeqByWorkspace.get(workspaceId) ?? 0;
      if (seq > prev) {
        lastSeqByWorkspace.set(workspaceId, seq);
      }
    },
    getState() {
      return state;
    },
  };
}
