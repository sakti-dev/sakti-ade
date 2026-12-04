import { describe, expect, it, vi } from "vitest";
import { createWsClient } from "../ws-client";

class MockWebSocket {
  static CONNECTING = 0;
  static OPEN = 1;
  static CLOSING = 2;
  static CLOSED = 3;

  readyState = MockWebSocket.CONNECTING;
  sent: string[] = [];
  url: string;
  private listeners = new Map<string, Set<(event: unknown) => void>>();

  constructor(url: string) {
    this.url = url;
    MockWebSocket.instances.push(this);
  }

  static instances: MockWebSocket[] = [];

  addEventListener(type: string, listener: (event: unknown) => void): void {
    const set = this.listeners.get(type) ?? new Set();
    set.add(listener);
    this.listeners.set(type, set);
  }

  send(data: string): void {
    this.sent.push(data);
  }

  close(): void {
    this.readyState = MockWebSocket.CLOSED;
    this.emit("close", {});
  }

  emit(type: string, event: unknown): void {
    if (type === "open") {
      this.readyState = MockWebSocket.OPEN;
    }
    for (const listener of this.listeners.get(type) ?? []) {
      listener(event);
    }
  }
}

describe("ws-client", () => {
  it("tracks monotonic seq per workspace and includes afterSeq on reconnect", () => {
    vi.useFakeTimers();
    MockWebSocket.instances = [];

    const client = createWsClient({
      WebSocketImpl: MockWebSocket as unknown as typeof WebSocket,
      baseUrl: "http://127.0.0.1:4000",
      reconnectDelayMs: 100,
      token: "secret",
    });

    client.subscribe("ws-1");
    client.connect();

    const firstWs = MockWebSocket.instances[0]!;
    expect(firstWs.url).toBe("ws://127.0.0.1:4000/ws?token=secret");

    firstWs.emit("open", {});
    expect(client.getState()).toBe("connected");
    expect(firstWs.sent).toContain(JSON.stringify({ type: "workspace.subscribe", workspaceId: "ws-1" }));

    firstWs.emit("message", {
      data: JSON.stringify({
        seq: 7,
        turnId: "t1",
        type: "turn.ack",
        userBlockId: "b1",
        workspaceId: "ws-1",
      }),
    });
    expect(client.getLastSeq("ws-1")).toBe(7);

    // Simulate unexpected drop -> reconnects with afterSeq=7
    firstWs.emit("close", {});
    vi.advanceTimersByTime(100);

    const secondWs = MockWebSocket.instances[1]!;
    expect(secondWs.url).toBe("ws://127.0.0.1:4000/ws?token=secret&afterSeq=7");

    client.disconnect();
    vi.useRealTimers();
  });
});
