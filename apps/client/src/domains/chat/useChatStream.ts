import { cleanup, computed, effect, signal } from "nsh";
import { hostOrigin } from "~/shared/host/host-connection";
import { counter, decodeFrame, record, type StreamFrame, type StreamTarget } from "./stream-wire";

export function useChatStream(target: () => StreamTarget | undefined) {
  const scope = computed(() => target()?.scope);
  const id = computed(() => target()?.id);
  const empty: ReadonlyMap<string, readonly StreamFrame[]> = new Map();
  const state = signal({ scope: scope(), id: id(), turns: empty });
  const turns = computed(() => {
    const current = state();
    return current.scope === scope() && current.id === id() ? current.turns : empty;
  });
  effect(() => {
    const streamScope = scope();
    const streamId = id();
    if (!streamScope || !streamId) return;
    const key: StreamTarget = { scope: streamScope, id: streamId };
    const owner = new AbortController();
    const endpoint = hostOrigin + "/v1/chat-stream/" + key.scope + "/" + encodeURIComponent(key.id);
    const socketUrl = hostOrigin.replace(/^http/, "ws") + "/v1/ws";
    let socket: WebSocket | undefined;
    let retry: ReturnType<typeof setTimeout> | undefined;
    let flush: ReturnType<typeof setTimeout> | undefined;
    let heartbeat: ReturnType<typeof setInterval> | undefined;
    let pending: StreamFrame[] = [];
    let cursor = 0;
    let retryDelay = 300;
    let lastFrameAt = 0;

    function apply(events: StreamFrame[], mode: "live" | "snapshot" | "older") {
      const next = new Map(turns());
      const updates = new Map<string, StreamFrame[]>();
      for (const frame of events) {
        if (mode === "older" && next.has(frame.turn_id)) continue;
        const current =
          updates.get(frame.turn_id) ??
          (mode === "live" ? [...(next.get(frame.turn_id) ?? [])] : []);
        const previous = current.at(-1);
        if (
          frame.event.type === "text_delta" &&
          previous?.event.type === "text_delta" &&
          previous.event.delta.length + frame.event.delta.length <= 8192
        ) {
          current[current.length - 1] = {
            ...previous,
            event: { type: "text_delta", delta: previous.event.delta + frame.event.delta },
          };
        } else {
          current.push(frame);
        }
        updates.set(frame.turn_id, current);
      }
      for (const [turn, frames] of updates) next.set(turn, frames);
      if (next.size > 80) {
        const oldest = [...next].sort(([, a], [, b]) => (a[0]?.seq ?? 0) - (b[0]?.seq ?? 0));
        for (const [turn] of oldest.slice(0, next.size - 80)) next.delete(turn);
      }
      if (updates.size) state.set({ ...key, turns: next });
    }

    function flushFrames() {
      clearTimeout(flush);
      flush = undefined;
      apply(pending, "live");
      pending = [];
    }

    function reconnect() {
      if (owner.signal.aborted || retry !== undefined) return;
      flushFrames();
      const previous = socket;
      socket = undefined;
      previous?.close();
      clearInterval(heartbeat);
      retry = setTimeout(() => {
        retry = undefined;
        void connect();
      }, retryDelay);
      retryDelay = Math.min(retryDelay * 2, 8000);
    }

    async function readSnapshot(before?: number) {
      const response = await fetch(before ? endpoint + "?before=" + before : endpoint, {
        cache: "no-store",
        signal: AbortSignal.any([owner.signal, AbortSignal.timeout(6000)]),
      });
      if (!response.ok) throw new Error("Chat stream snapshot unavailable");
      const snapshot: unknown = await response.json();
      if (!record(snapshot) || !counter(snapshot.cursor) || !Array.isArray(snapshot.events))
        throw new Error("Invalid chat stream snapshot");
      const frames = snapshot.events.flatMap((item) => decodeFrame(item, key) ?? []);
      return {
        cursor: snapshot.cursor,
        frames,
        before: counter(snapshot.before) ? snapshot.before : undefined,
      };
    }

    async function readOlder(before: number | undefined, connection: WebSocket) {
      // Fill in older visible turns without delaying the live subscription.
      for (let page = 0; page < 4 && before && !owner.signal.aborted; page += 1) {
        const older = await readSnapshot(before);
        if (owner.signal.aborted || socket !== connection) return;
        apply(older.frames, "older");
        if (!older.before || older.before >= before) return;
        before = older.before;
      }
    }

    async function connect() {
      try {
        const snapshot = await readSnapshot();
        if (owner.signal.aborted) return;
        apply(snapshot.frames, "snapshot");
        cursor = snapshot.cursor;

        const connection = new WebSocket(socketUrl);
        socket = connection;
        lastFrameAt = Date.now();
        connection.onopen = () => {
          if (socket !== connection) return;
          connection.send(JSON.stringify({ type: "subscribe", ...key, after_seq: cursor }));
          retryDelay = 300;
          void readOlder(snapshot.before, connection).catch(() => {});
        };
        connection.onmessage = (message) => {
          if (socket !== connection || typeof message.data !== "string") return;
          try {
            const raw: unknown = JSON.parse(message.data);
            const frame = decodeFrame(raw, key);
            if (!frame) {
              if (record(raw) && record(raw.event) && raw.event.type === "pong") {
                lastFrameAt = Date.now();
              }
              if (
                record(raw) &&
                raw.scope === key.scope &&
                raw.id === key.id &&
                raw.seq === cursor + 1
              ) {
                cursor += 1;
                lastFrameAt = Date.now();
              }
              return;
            }
            lastFrameAt = Date.now();
            if (frame.event.type === "resync_required" || frame.seq > cursor + 1) {
              reconnect();
              return;
            }
            if (frame.seq <= cursor) return;
            cursor = frame.seq;
            pending.push(frame);
            flush ??= setTimeout(flushFrames, 24);
          } catch {
            reconnect();
          }
        };
        connection.onerror = () => {
          if (socket === connection) reconnect();
        };
        connection.onclose = () => {
          if (socket === connection) reconnect();
        };
        heartbeat = setInterval(() => {
          const now = Date.now();
          if (now - lastFrameAt > 20000) reconnect();
          else if (connection.readyState === 1)
            connection.send(JSON.stringify({ type: "ping", ts_ms: now }));
        }, 5000);
      } catch {
        if (!owner.signal.aborted) reconnect();
      }
    }

    cleanup(() => {
      owner.abort();
      clearTimeout(retry);
      clearTimeout(flush);
      clearInterval(heartbeat);
      const previous = socket;
      socket = undefined;
      previous?.close();
    });
    void connect();
  });
  return turns;
}
