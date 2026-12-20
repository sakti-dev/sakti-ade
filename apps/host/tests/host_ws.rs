//! Real Host WebSocket hub, upgrade, TCP frames, replay and subscription lifecycle.
//! Only the wall clock is substituted; this standalone crate needs no SQLite service.
mod db {
    pub(crate) mod activity {
        pub(crate) fn now() -> u64 {
            170
        }
    }
}
#[allow(dead_code)]
mod support;
#[path = "../src/ws/mod.rs"]
mod ws;

use sakti_protocol::{
    CodemodeWsClientMessage as Command, CodemodeWsEnvelope as Envelope, CodemodeWsEvent as Event,
    ConversationScope::{self, Plan, Specify},
    WS_PATH,
};
use std::{future::Future, net::SocketAddr, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinHandle,
    time::timeout,
};
use ws::{WsHub, tests::delta};

// Timeouts are test failure bounds, never pacing/synchronization.
async fn bounded<T>(f: impl Future<Output = T>) -> T {
    timeout(Duration::from_secs(3), f)
        .await
        .expect("TCP fixture stalled")
}

struct Server {
    addr: SocketAddr,
    hub: WsHub,
    task: JoinHandle<()>,
}

impl Server {
    async fn start() -> Self {
        let hub = WsHub::new();
        let router = ws::router(hub.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        Self { addr, hub, task }
    }

    async fn connect(&self) -> Client {
        let (client, headers) = bounded(handshake(self.addr, "")).await;
        assert!(headers.starts_with("HTTP/1.1 101 "), "{headers}");
        assert!(headers.lines().any(|line| {
            let Some((name, value)) = line.split_once(':') else {
                return false;
            };
            name.eq_ignore_ascii_case("sec-websocket-accept")
                && value.trim() == "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        }));
        client
    }

    async fn count(&self, scope: ConversationScope, id: &str, expected: usize) {
        bounded(async {
            while self.hub.subscriber_count(scope, id) != expected {
                tokio::task::yield_now().await;
            }
        })
        .await;
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Client(TcpStream);

async fn handshake(addr: SocketAddr, extra: &str) -> (Client, String) {
    let mut s = TcpStream::connect(addr).await.unwrap();
    s.set_nodelay(true).unwrap();
    let request = format!(
        "GET {WS_PATH} HTTP/1.1\r\nHost: {addr}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n{extra}\r\n"
    );
    s.write_all(request.as_bytes()).await.unwrap();
    let mut headers = Vec::new();
    while !headers.ends_with(b"\r\n\r\n") {
        assert!(headers.len() < 8192, "unbounded response headers");
        headers.push(s.read_u8().await.unwrap());
    }
    (Client(s), String::from_utf8(headers).unwrap())
}

impl Client {
    async fn frame(&mut self, opcode: u8, data: &[u8]) {
        let mut bytes = vec![0x80 | opcode];
        if data.len() < 126 {
            bytes.push(0x80 | data.len() as u8);
        } else {
            bytes.push(0x80 | 126);
            bytes.extend_from_slice(&u16::try_from(data.len()).unwrap().to_be_bytes());
        }
        let mask = uuid::Uuid::new_v4();
        let mask = &mask.as_bytes()[..4];
        bytes.extend_from_slice(mask);
        bytes.extend(data.iter().enumerate().map(|(i, b)| *b ^ mask[i % 4]));
        bounded(self.0.write_all(&bytes)).await.unwrap();
    }

    async fn cmd(&mut self, msg: Command) {
        self.frame(1, &serde_json::to_vec(&msg).unwrap()).await;
    }

    async fn sub(&mut self, scope: ConversationScope, id: &str, after_seq: Option<u64>) {
        self.cmd(Command::Subscribe {
            scope,
            id: id.into(),
            after_seq,
        })
        .await;
    }

    async fn read(&mut self) -> (u8, Vec<u8>) {
        bounded(async {
            let first = self.0.read_u8().await.unwrap();
            let second = self.0.read_u8().await.unwrap();
            assert_eq!(first & 0xf0, 0x80, "fragmented or extension frame");
            assert_eq!(second & 0x80, 0, "server frames are not masked");
            let len = match second {
                126 => u64::from(self.0.read_u16().await.unwrap()),
                127 => self.0.read_u64().await.unwrap(),
                n => u64::from(n),
            };
            assert!(len <= 64 * 1024, "unexpectedly large test frame");
            let mut body = vec![0; len as usize];
            self.0.read_exact(&mut body).await.unwrap();
            (first & 0xf, body)
        })
        .await
    }

    async fn env(&mut self) -> Envelope {
        let (opcode, data) = self.read().await;
        assert_eq!(opcode, 1, "expected one complete JSON text frame");
        serde_json::from_slice(&data).unwrap()
    }

    // Ordered inbound application Pong is a barrier for preceding commands.
    async fn barrier(&mut self) {
        self.cmd(Command::Ping { ts_ms: 73 }).await;
        let env = self.env().await;
        assert_eq!(env.event, Event::Pong { ts_ms: 73 });
        assert_eq!(
            (env.seq, env.scope, env.id.as_str(), env.turn_id.as_str()),
            (0, Plan, "", "")
        );
    }
}

#[tokio::test]
async fn production_captain_publishes_partial_text_to_its_conversation() {
    let case = support::Case::new();
    let host = case.start().await;
    let addr = host
        .origin
        .strip_prefix("http://")
        .unwrap()
        .parse()
        .unwrap();
    let (mut client, headers) = bounded(handshake(addr, "")).await;
    assert!(headers.starts_with("HTTP/1.1 101 "));
    client.sub(Plan, "captain", None).await;
    client.barrier().await;

    let request_id = support::id();
    host.post(
        "/v1/plan/turns",
        &serde_json::json!({"request_id":request_id,"text":"hold:stream"}),
        202,
    )
    .await;
    loop {
        let envelope = client.env().await;
        assert_eq!(envelope.scope, Plan);
        assert_eq!(envelope.id, "captain");
        assert_eq!(envelope.turn_id, request_id);
        match envelope.event {
            Event::TextDelta { delta } => {
                assert_eq!(delta, "Partial hold:stream");
                break;
            }
            Event::TurnFinished { .. } => panic!("Captain finished before publishing text"),
            _ => {}
        }
    }
    let snapshot = host.get("/v1/plan").await;
    assert_eq!(snapshot["turns"][0]["status"], "running");
    let stream = host.get("/v1/chat-stream/plan/captain").await;
    assert!(stream["cursor"].as_u64().unwrap() > 0);
    assert!(stream["events"].as_array().unwrap().iter().any(|frame| {
        frame["turn_id"] == request_id && frame["event"]["delta"] == "Partial hold:stream"
    }));
    drop(client);
    host.stop().await;
    let reopened = case.start().await;
    let restored = reopened.get("/v1/chat-stream/plan/captain").await;
    assert_eq!(restored["events"][0], stream["events"][0]);
    assert!(restored["cursor"].as_u64().unwrap() >= stream["cursor"].as_u64().unwrap());
    reopened.stop().await;
}

#[tokio::test]
async fn captain_replays_progress_tool_activity_and_final_reply_in_order() {
    let case = support::Case::new();
    let host = case.start().await;
    let addr = host
        .origin
        .strip_prefix("http://")
        .unwrap()
        .parse()
        .unwrap();
    let (mut client, _) = bounded(handshake(addr, "")).await;
    client.sub(Plan, "captain", None).await;
    client.barrier().await;
    let request_id = support::id();
    host.post(
        "/v1/plan/turns",
        &serde_json::json!({
            "request_id": request_id, "text": "timeline:projects",
        }),
        202,
    )
    .await;

    let mut live = Vec::new();
    loop {
        let frame = client.env().await;
        assert_eq!(frame.turn_id, request_id);
        let finished = matches!(frame.event, Event::TurnFinished { .. });
        live.push(frame);
        if finished {
            break;
        }
    }
    let progress = live.iter().position(|frame| {
        matches!(&frame.event, Event::TextDelta { delta } if delta == "Checking the available projects.")
    }).unwrap();
    let tool = live
        .iter()
        .position(|frame| matches!(&frame.event, Event::ToolDispatched { .. }))
        .unwrap();
    let final_reply = live.iter().position(|frame| {
        matches!(&frame.event, Event::TextDelta { delta } if delta == "Project check finished.")
    }).unwrap();
    assert!(progress < tool && tool < final_reply);
    assert!(live.iter().any(|frame| {
        matches!(&frame.event, Event::ScriptUpdated { script } if script.label.as_deref() == Some("List projects"))
    }));
    let snapshot = host.get("/v1/chat-stream/plan/captain").await;
    assert_eq!(snapshot["events"], serde_json::to_value(&live).unwrap());
    drop(client);
    host.stop().await;
    let reopened = case.start().await;
    assert_eq!(reopened.get("/v1/chat-stream/plan/captain").await, snapshot);
    reopened.stop().await;
}

#[tokio::test]
async fn seven_live_events_are_seven_distinct_immediate_frames() {
    let server = Server::start().await;
    let mut client = server.connect().await;
    client.sub(Plan, "conv-1", None).await;
    client.barrier().await;
    let events: Vec<_> = ws::tests::examples()
        .into_iter()
        .filter(|e| {
            matches!(
                e,
                Event::TextDelta { .. }
                    | Event::ThinkingDelta { .. }
                    | Event::ToolStarted { .. }
                    | Event::ToolFinished { .. }
                    | Event::ApprovalPending { .. }
                    | Event::TurnFinished { .. }
            )
        })
        .collect();
    assert_eq!(events.len(), 7);
    for (i, event) in events.into_iter().enumerate() {
        server.hub.publish(Plan, "conv-1", "t", event.clone());
        // No following publication exists to flush/coalesce this one.
        let env = client.env().await;
        assert_eq!(env.seq, i as u64 + 1);
        assert_eq!(
            (env.scope, env.id.as_str(), env.turn_id.as_str()),
            (Plan, "conv-1", "t")
        );
        assert_eq!(env.event, event);
    }
}

#[tokio::test]
async fn multiplex_unsubscribe_and_replace_do_not_leak_frames() {
    let server = Server::start().await;
    let mut c = server.connect().await;
    for (scope, id) in [(Plan, "c1"), (Specify, "m1"), (Specify, "c1")] {
        c.sub(scope, id, None).await;
    }
    c.barrier().await;
    for (scope, id) in [(Specify, "c1"), (Plan, "c1"), (Specify, "m1")] {
        server.hub.publish(scope, id, "turn", delta(id));
        let env = c.env().await;
        assert_eq!((env.scope, env.id.as_str(), env.seq), (scope, id, 1));
    }
    c.cmd(Command::Unsubscribe {
        scope: Plan,
        id: "c1".into(),
    })
    .await;
    c.barrier().await;
    server.count(Plan, "c1", 0).await;
    server.hub.publish(Plan, "c1", "old", delta("excluded"));
    server.hub.publish(Specify, "m1", "turn", delta("only m1"));
    let kept = c.env().await;
    assert_eq!((kept.scope, kept.id.as_str(), kept.seq), (Specify, "m1", 2));
    c.sub(Plan, "c1", Some(1)).await;
    assert_eq!(c.env().await.event, delta("excluded")); // only via explicit replay
    c.sub(Plan, "c1", None).await;
    c.barrier().await;
    server.count(Plan, "c1", 1).await;
    server.hub.publish(Plan, "c1", "live", delta("once"));
    assert_eq!(c.env().await.seq, 3);
    c.barrier().await; // no duplicate frame from the replaced forwarder
    // Flood before replacing the subscription. Frames already written before
    // the Ping barrier are legal; no queued old-generation frame may follow it.
    for _ in 0..128 {
        server
            .hub
            .publish(Plan, "c1", "old-generation", delta("burst"));
    }
    c.sub(Plan, "c1", None).await;
    c.cmd(Command::Ping { ts_ms: 99 }).await;
    loop {
        let env = c.env().await;
        if env.event == (Event::Pong { ts_ms: 99 }) {
            break;
        }
        assert_eq!(env.turn_id, "old-generation");
    }
    server
        .hub
        .publish(Plan, "c1", "new-generation", delta("last"));
    assert_eq!(c.env().await.turn_id, "new-generation");
}

#[tokio::test]
async fn reconnect_replays_then_continues_and_future_cursor_resyncs() {
    let server = Server::start().await;
    let mut first = server.connect().await;
    first.sub(Plan, "conv", None).await;
    first.barrier().await;
    for i in 1..=2 {
        server.hub.publish(Plan, "conv", "t", delta("a"));
        assert_eq!(first.env().await.seq, i);
    }
    drop(first);
    for _ in 3..=5 {
        server.hub.publish(Plan, "conv", "t", delta("b"));
    }
    let mut second = server.connect().await;
    second.sub(Plan, "conv", Some(2)).await;
    for i in 3..=5 {
        assert_eq!(second.env().await.seq, i);
    }
    second.barrier().await;

    let mut stale = server.connect().await;
    stale.sub(Plan, "conv", Some(999)).await;
    let resync = stale.env().await;
    assert!(matches!(resync.event, Event::ResyncRequired { .. }));
    assert_eq!(
        (resync.seq, resync.scope, resync.id.as_str()),
        (5, Plan, "conv")
    );
    server.hub.publish(Plan, "conv", "t", delta("live"));
    assert_eq!(stale.env().await.seq, 6);
    assert_eq!(second.env().await.seq, 6);
    stale.frame(9, b"ws-ping").await;
    assert_eq!(stale.read().await, (10, b"ws-ping".to_vec()));
    stale.frame(8, &1000u16.to_be_bytes()).await;
    assert_eq!(stale.read().await, (8, 1000u16.to_be_bytes().to_vec()));
}

#[tokio::test(flavor = "current_thread")]
async fn lag_reports_exact_gap_then_continues_after_it() {
    let server = Server::start().await;
    let mut c = server.connect().await;
    c.sub(Plan, "burst", None).await;
    c.barrier().await;
    // No await on this one-thread runtime: no socket/forwarder can drain the
    // broadcast ring during the burst, independent of TCP kernel buffer sizes.
    for _ in 0..ws::CHANNEL_CAPACITY + 8 {
        server.hub.publish(Plan, "burst", "t", delta("x"));
    }
    let missed = c.env().await;
    assert_eq!(missed.seq, 8);
    assert!(
        matches!(missed.event, Event::ResyncRequired { reason } if reason == "lagged by 8 events")
    );
    assert_eq!(c.env().await.seq, 9);
    assert_eq!(c.env().await.seq, 10);
}

#[tokio::test]
async fn tcp_disconnect_releases_all_streams_even_while_idle() {
    let server = Server::start().await;
    let mut c = server.connect().await;
    for scope in [Plan, Specify] {
        c.sub(scope, "active", None).await;
    }
    c.barrier().await;
    for scope in [Plan, Specify] {
        assert_eq!(server.hub.subscriber_count(scope, "active"), 1);
    }
    drop(c);
    for scope in [Plan, Specify] {
        server.count(scope, "active", 0).await;
    }
}

#[tokio::test]
async fn rejects_foreign_origin_invalid_commands_and_subscription_overflow() {
    let server = Server::start().await;
    let (_, headers) = bounded(handshake(server.addr, "Origin: https://example.org\r\n")).await;
    assert!(headers.starts_with("HTTP/1.1 403 "), "{headers}");
    let mut c = server.connect().await;
    c.frame(1, b"{").await;
    assert!(
        matches!(c.env().await.event, Event::ResyncRequired { reason } if reason == "invalid_client_message")
    );
    for id in ["", "bad\n", &"x".repeat(129)] {
        c.sub(Plan, id, None).await;
        assert!(matches!(c.env().await.event, Event::ResyncRequired { .. }));
        assert_eq!(server.hub.subscriber_count(Plan, id), 0);
    }
    for n in 0..32 {
        c.sub(Plan, &n.to_string(), None).await;
    }
    c.sub(Plan, "overflow", None).await;
    assert!(
        matches!(c.env().await.event, Event::ResyncRequired { reason } if reason == "subscription_limit")
    );
    assert_eq!(server.hub.subscriber_count(Plan, "overflow"), 0);
    c.sub(Plan, "31", None).await; // replacing at the limit is legal
    c.barrier().await;
    server.count(Plan, "31", 1).await;
}

#[tokio::test]
async fn over_limit_frame_closes_and_releases_receiver() {
    let server = Server::start().await;
    let mut c = server.connect().await;
    c.sub(Plan, "bounded", None).await;
    c.barrier().await;
    c.frame(1, &vec![b'x'; 16 * 1024 + 1]).await;
    server.count(Plan, "bounded", 0).await;
}
