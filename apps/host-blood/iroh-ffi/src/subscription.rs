//! Per-subscriber conversation activity transport over Iroh.
//!
//! The Blood side owns the journal read, cursor rules, wire projection, and
//! resync frames through the existing `sakti_iroh_poll` C ABI. This module owns
//! only the stream lifecycle: one accepted stream per connection, a private
//! two-word cursor state for each subscriber, JSON/LF framing, flow-controlled
//! writes, a bounded write deadline, and explicit shutdown/cancellation.
//!
//! The caller passes a `poll` closure that invokes the Blood ABI (normally
//! wrapped in the same `blood_thread_enter`/`leave` boundary as request
//! dispatch). It must preserve the existing poll contract: positive length is
//! a frame, zero is idle, and negative length is a terminal frame followed by
//! stream finish.
//!
//! Wiring seam for `main.rs`:
//!
//! ```ignore
//! mod subscription;
//!
//! let poll = |request: &[u8], state: &mut [u64; 2], output: &mut [u8]| {
//!     with_blood_thread(library, || unsafe {
//!         poll_fn(
//!             request.as_ptr(),
//!             request.len(),
//!             state.as_mut_ptr(),
//!             state.len(),
//!             output.as_mut_ptr(),
//!             output.len(),
//!         )
//!     })
//! };
//! let outcome = subscription::serve_subscription(
//!     &connection,
//!     poll,
//!     subscription::SubscriptionConfig::default(),
//!     shutdown,
//! )
//! .await?;
//! ```
//!
//! The outer handshake timeout belongs only to the handshake: a long-lived
//! subscription must not be wrapped in the request timeout.

use std::{future::Future, pin::pin, time::Duration};

use anyhow::{Context, Result, anyhow, ensure};
use iroh::endpoint::{Connection, ConnectionError, StoppedError, VarInt, WriteError};
use tokio::time::{Instant, sleep, sleep_until};

/// One subscription request is bounded like any other transport request.
pub const MAX_REQUEST: usize = 64 * 1024;
/// The Blood poll buffer contract requires at least 64 KiB of output space.
pub const MAX_FRAME: usize = 64 * 1024;
/// Default interval between idle journal reads.
pub const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(100);
/// A subscriber that cannot accept one frame within this bound is reset.
pub const DEFAULT_WRITE_DEADLINE: Duration = Duration::from_secs(5);
const OPEN_DEADLINE: Duration = Duration::from_secs(60);

const RESET_SLOW_CONSUMER: u32 = 1;
const RESET_SHUTDOWN: u32 = 2;

/// Bounds for one subscription stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubscriptionConfig {
    pub poll_interval: Duration,
    pub write_deadline: Duration,
    pub max_request: usize,
    pub max_frame: usize,
}

impl Default for SubscriptionConfig {
    fn default() -> Self {
        Self {
            poll_interval: DEFAULT_POLL_INTERVAL,
            write_deadline: DEFAULT_WRITE_DEADLINE,
            max_request: MAX_REQUEST,
            max_frame: MAX_FRAME,
        }
    }
}

/// Why a subscription stream stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubscriptionOutcome {
    /// The peer closed the connection cleanly before the stream terminated.
    Disconnected,
    /// A terminal frame was written, finished, and acknowledged or reset by the peer.
    Terminated,
    /// The peer did not accept a frame within the write deadline; the stream was reset.
    SlowConsumer,
    /// The Host stopped and explicitly cancelled the stream.
    Shutdown,
}

/// Serve one subscription stream on `connection` until it terminates, disconnects,
/// is cancelled by `shutdown`, or exceeds the bounded write deadline.
///
/// Each call owns its own `[u64; 2]` poll state, so subscribers on different
/// connections (or repeated subscriptions) advance independent cursors. A poll
/// happens only after the previous frame has been handed to Iroh's flow
/// control; no frame is polled or queued while a write is blocked.
pub async fn serve_subscription<P, S>(
    connection: &Connection,
    mut poll: P,
    config: SubscriptionConfig,
    shutdown: S,
) -> Result<SubscriptionOutcome>
where
    P: FnMut(&[u8], &mut [u64; 2], &mut [u8]) -> Result<i32>,
    S: Future<Output = ()>,
{
    ensure!(
        config.max_request > 0,
        "subscription request bound must be nonzero"
    );
    ensure!(
        config.max_frame > 0,
        "subscription frame bound must be nonzero"
    );
    let mut shutdown = pin!(shutdown);
    let open_deadline = Instant::now() + OPEN_DEADLINE;

    let (mut send, mut recv) = tokio::select! {
        biased;
        _ = &mut shutdown => return Ok(SubscriptionOutcome::Shutdown),
        reason = connection.closed() => return connection_end(reason),
        _ = sleep_until(open_deadline) => return Err(anyhow!("Iroh subscription stream timed out")),
        accepted = connection.accept_bi() => {
            accepted.context("Iroh rejected a subscription stream")?
        }
    };

    let request = tokio::select! {
        biased;
        _ = &mut shutdown => {
            let _ = send.reset(VarInt::from(RESET_SHUTDOWN));
            return Ok(SubscriptionOutcome::Shutdown);
        }
        reason = connection.closed() => {
            let _ = send.reset(VarInt::from(RESET_SHUTDOWN));
            return connection_end(reason);
        }
        _ = sleep_until(open_deadline) => return Err(anyhow!("Iroh subscription request timed out")),
        read = recv.read_to_end(config.max_request) => {
            read.context("Iroh subscription request exceeded the transport limit")?
        }
    };

    // Opaque per-subscriber state, matching the Blood poll ABI: [started, cursor].
    let mut state = [0u64; 2];
    let mut output = vec![0u8; config.max_frame];
    let mut line = Vec::with_capacity(config.max_frame + 1);

    loop {
        let result = poll(&request, &mut state, &mut output)?;
        if result == 0 {
            let idle = sleep(config.poll_interval);
            tokio::pin!(idle);
            tokio::select! {
                biased;
                _ = &mut shutdown => {
                    let _ = send.reset(VarInt::from(RESET_SHUTDOWN));
                    return Ok(SubscriptionOutcome::Shutdown);
                }
                reason = connection.closed() => {
                    let _ = send.reset(VarInt::from(RESET_SHUTDOWN));
                    return connection_end(reason);
                }
                stopped = send.stopped() => {
                    return match stopped {
                        Ok(_) => Ok(SubscriptionOutcome::Disconnected),
                        Err(error) => stopped_end(error),
                    };
                }
                _ = &mut idle => {}
            }
            continue;
        }

        let terminal = result < 0;
        let length = result.unsigned_abs() as usize;
        ensure!(
            length > 0 && length <= output.len(),
            "invalid Blood subscription frame length {length}"
        );
        line.clear();
        line.extend_from_slice(&output[..length]);
        line.push(b'\n');

        let deadline = Instant::now() + config.write_deadline;
        let written = tokio::select! {
            biased;
            _ = &mut shutdown => {
                let _ = send.reset(VarInt::from(RESET_SHUTDOWN));
                return Ok(SubscriptionOutcome::Shutdown);
            }
            reason = connection.closed() => {
                let _ = send.reset(VarInt::from(RESET_SHUTDOWN));
                return connection_end(reason);
            }
            _ = sleep_until(deadline) => {
                // Drop locally buffered stream data and notify the peer so this
                // slow subscriber cannot pin a task or hold flow-control credit.
                let _ = send.reset(VarInt::from(RESET_SLOW_CONSUMER));
                return Ok(SubscriptionOutcome::SlowConsumer);
            }
            written = send.write_all(&line) => written,
        };
        if let Err(error) = written {
            return write_end(error);
        }

        if terminal {
            send.finish()
                .context("Iroh could not finish the subscription stream")?;
            let ack_deadline = Instant::now() + config.write_deadline;
            let acknowledged = tokio::select! {
                biased;
                _ = &mut shutdown => {
                    let _ = send.reset(VarInt::from(RESET_SHUTDOWN));
                    return Ok(SubscriptionOutcome::Shutdown);
                }
                reason = connection.closed() => {
                    return connection_end(reason);
                }
                result = tokio::time::timeout_at(ack_deadline, send.stopped()) => result,
            };
            return match acknowledged {
                Ok(Ok(_)) => Ok(SubscriptionOutcome::Terminated),
                Ok(Err(error)) => stopped_end(error),
                Err(_) => {
                    let _ = send.reset(VarInt::from(RESET_SLOW_CONSUMER));
                    Ok(SubscriptionOutcome::SlowConsumer)
                }
            };
        }
    }
}

fn connection_end(reason: ConnectionError) -> Result<SubscriptionOutcome> {
    match reason {
        ConnectionError::ApplicationClosed(close) if close.error_code == VarInt::from(0u32) => {
            Ok(SubscriptionOutcome::Disconnected)
        }
        ConnectionError::LocallyClosed => Ok(SubscriptionOutcome::Disconnected),
        other => Err(anyhow!("Iroh connection closed: {other}")),
    }
}

fn write_end(error: WriteError) -> Result<SubscriptionOutcome> {
    match error {
        WriteError::Stopped(_) | WriteError::ClosedStream => Ok(SubscriptionOutcome::Disconnected),
        WriteError::ConnectionLost(reason) => connection_end(reason),
        WriteError::ZeroRttRejected => Err(anyhow!("Iroh subscription 0-RTT was rejected")),
    }
}

fn stopped_end(error: StoppedError) -> Result<SubscriptionOutcome> {
    match error {
        StoppedError::ConnectionLost(reason) => connection_end(reason),
        StoppedError::ZeroRttRejected => Err(anyhow!("Iroh subscription 0-RTT was rejected")),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering},
        },
        time::Duration,
    };

    use anyhow::{Result, bail};
    use iroh::{
        Endpoint, EndpointAddr, RelayMode,
        endpoint::{Connection, QuicTransportConfig, RecvStream, VarInt, presets},
    };
    use tokio::sync::mpsc;

    use super::*;

    const ALPN: &[u8] = b"sakti/subscription-test/1";

    async fn bind(transport: Option<QuicTransportConfig>) -> Endpoint {
        let mut builder = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr("127.0.0.1:0".parse::<std::net::SocketAddr>().unwrap())
            .unwrap()
            .alpns(vec![ALPN.to_vec()]);
        if let Some(transport) = transport {
            builder = builder.transport_config(transport);
        }
        builder.bind().await.unwrap()
    }

    fn loopback_address(server: &Endpoint) -> EndpointAddr {
        let socket = server
            .bound_sockets()
            .into_iter()
            .find(|socket| socket.ip().is_loopback())
            .unwrap();
        EndpointAddr::new(server.id()).with_ip_addr(socket)
    }

    fn frame(seq: u64) -> String {
        format!(
            "{{\"seq\":{seq},\"scope\":\"plan\",\"id\":\"captain\",\"turn_id\":\"turn-{seq}\",\"ts_ms\":{seq},\"event\":{{\"type\":\"text_delta\",\"delta\":\"chunk-{seq}\"}}}}"
        )
    }

    #[derive(Default)]
    struct Feed {
        frames: Mutex<Vec<String>>,
        terminal: Mutex<Option<String>>,
        polls: AtomicUsize,
    }

    impl Feed {
        fn publish(&self, line: String) {
            let mut frames = self.frames.lock().unwrap();
            frames.push(line);
        }

        fn finish(&self, line: String) {
            *self.terminal.lock().unwrap() = Some(line);
        }

        fn polls(&self) -> usize {
            self.polls.load(Ordering::SeqCst)
        }
    }

    fn parse_after_seq(request: &[u8]) -> u64 {
        let text = std::str::from_utf8(request).unwrap();
        let marker = "\"after_seq\":";
        let start = text.find(marker).unwrap() + marker.len();
        let digits: String = text[start..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        digits.parse().unwrap()
    }

    fn fake_poll(feed: Arc<Feed>) -> impl FnMut(&[u8], &mut [u64; 2], &mut [u8]) -> Result<i32> {
        move |request, state, output| {
            feed.polls.fetch_add(1, Ordering::SeqCst);
            if state[0] == 0 {
                state[0] = 1;
                state[1] = parse_after_seq(request);
            }
            let frames = feed.frames.lock().unwrap();
            let head = frames.len() as u64;
            let cursor = state[1];
            if cursor > head {
                let line = format!(
                    "{{\"seq\":{head},\"scope\":\"plan\",\"id\":\"captain\",\"turn_id\":\"\",\"ts_ms\":0,\"event\":{{\"type\":\"resync_required\",\"reason\":\"cursor ahead of head\"}}}}"
                );
                let bytes = line.as_bytes();
                output[..bytes.len()].copy_from_slice(bytes);
                return Ok(-(bytes.len() as i32));
            }
            if cursor == head {
                let terminal = feed.terminal.lock().unwrap();
                let Some(line) = terminal.as_ref() else {
                    return Ok(0);
                };
                let bytes = line.as_bytes();
                if bytes.len() > output.len() {
                    bail!("terminal frame exceeds output buffer");
                }
                output[..bytes.len()].copy_from_slice(bytes);
                return Ok(-(bytes.len() as i32));
            }
            let line = &frames[cursor as usize];
            let bytes = line.as_bytes();
            if bytes.len() > output.len() {
                bail!("frame exceeds output buffer");
            }
            output[..bytes.len()].copy_from_slice(bytes);
            state[1] = cursor + 1;
            Ok(bytes.len() as i32)
        }
    }

    struct FrameReader {
        recv: RecvStream,
        buffer: Vec<u8>,
    }

    impl FrameReader {
        fn new(recv: RecvStream) -> Self {
            Self {
                recv,
                buffer: Vec::new(),
            }
        }

        async fn next_line(&mut self) -> Result<Option<String>> {
            loop {
                if let Some(position) = self.buffer.iter().position(|byte| *byte == b'\n') {
                    let line = String::from_utf8(self.buffer.drain(..=position).collect())?;
                    return Ok(Some(line.trim_end_matches('\n').to_owned()));
                }
                let Some(chunk) = self.recv.read_chunk(64 * 1024).await? else {
                    if self.buffer.is_empty() {
                        return Ok(None);
                    }
                    let line = String::from_utf8(std::mem::take(&mut self.buffer))?;
                    return Ok(Some(line));
                };
                self.buffer.extend_from_slice(&chunk);
            }
        }
    }

    async fn open_subscription(connection: &Connection, after_seq: u64) -> Result<FrameReader> {
        let (mut send, recv) = connection.open_bi().await?;
        let request = format!(
            "{{\"type\":\"subscribe\",\"scope\":\"plan\",\"id\":\"captain\",\"after_seq\":{after_seq}}}"
        );
        send.write_all(request.as_bytes()).await?;
        send.finish()?;
        Ok(FrameReader::new(recv))
    }

    struct Outcome {
        result: Result<SubscriptionOutcome>,
    }

    fn spawn_server(
        server: Endpoint,
        feed: Arc<Feed>,
        config: SubscriptionConfig,
        connections: usize,
    ) -> (
        tokio::task::JoinHandle<()>,
        mpsc::UnboundedReceiver<Outcome>,
    ) {
        let (tx, rx) = mpsc::unbounded_channel();
        let handle = tokio::spawn(async move {
            let mut tasks = tokio::task::JoinSet::new();
            for _ in 0..connections {
                let incoming = server.accept().await.unwrap();
                let connection = incoming.await.unwrap();
                let feed = Arc::clone(&feed);
                let tx = tx.clone();
                tasks.spawn(async move {
                    let result = serve_subscription(
                        &connection,
                        fake_poll(feed),
                        config,
                        std::future::pending::<()>(),
                    )
                    .await;
                    connection.close(VarInt::from(0u32), b"complete");
                    let _ = tx.send(Outcome { result });
                });
            }
            while let Some(joined) = tasks.join_next().await {
                joined.unwrap();
            }
            server.close().await;
        });
        (handle, rx)
    }

    fn test_config() -> SubscriptionConfig {
        SubscriptionConfig {
            poll_interval: Duration::from_millis(5),
            write_deadline: Duration::from_millis(500),
            max_request: 4096,
            max_frame: MAX_FRAME,
        }
    }

    #[tokio::test]
    async fn disconnect_resumes_from_last_applied_seq_and_cursors_are_independent() {
        let server = bind(None).await;
        let address = loopback_address(&server);
        let feed = Arc::new(Feed::default());
        feed.publish(frame(1));
        feed.publish(frame(2));
        let (server_handle, mut outcomes) =
            spawn_server(server, Arc::clone(&feed), test_config(), 3);
        let client = bind(None).await;

        // A second subscriber replaying from the beginning.
        let healthy = client.connect(address.clone(), ALPN).await.unwrap();
        let mut healthy_reader = open_subscription(&healthy, 0).await.unwrap();
        assert_eq!(healthy_reader.next_line().await.unwrap().unwrap(), frame(1));

        // The first subscriber disconnects after applying only seq 1.
        let first = client.connect(address.clone(), ALPN).await.unwrap();
        let mut first_reader = open_subscription(&first, 0).await.unwrap();
        assert_eq!(first_reader.next_line().await.unwrap().unwrap(), frame(1));
        first.close(VarInt::from(0u32), b"client disconnect");
        first.closed().await;

        // A third frame commits while the first subscriber is gone.
        feed.publish(frame(3));

        // The first subscriber resumes from its last applied sequence.
        let resumed = client.connect(address.clone(), ALPN).await.unwrap();
        let mut resumed_reader = open_subscription(&resumed, 1).await.unwrap();
        assert_eq!(resumed_reader.next_line().await.unwrap().unwrap(), frame(2));
        assert_eq!(resumed_reader.next_line().await.unwrap().unwrap(), frame(3));

        // The healthy subscriber keeps its own cursor and receives the same tail.
        assert_eq!(healthy_reader.next_line().await.unwrap().unwrap(), frame(2));
        assert_eq!(healthy_reader.next_line().await.unwrap().unwrap(), frame(3));

        resumed.close(VarInt::from(0u32), b"resumed complete");
        healthy.close(VarInt::from(0u32), b"healthy complete");
        let first_outcome = tokio::time::timeout(Duration::from_secs(2), outcomes.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(first_outcome.result.unwrap() == SubscriptionOutcome::Disconnected);
        let second = tokio::time::timeout(Duration::from_secs(2), outcomes.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(second.result.unwrap(), SubscriptionOutcome::Disconnected);
        let third = tokio::time::timeout(Duration::from_secs(2), outcomes.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(third.result.unwrap(), SubscriptionOutcome::Disconnected);
        server_handle.await.unwrap();
        client.close().await;
    }

    #[tokio::test]
    async fn ahead_of_head_emits_terminal_resync_frame_and_finishes() {
        let server = bind(None).await;
        let address = loopback_address(&server);
        let feed = Arc::new(Feed::default());
        feed.publish(frame(1));
        feed.publish(frame(2));
        let (server_handle, mut outcomes) =
            spawn_server(server, Arc::clone(&feed), test_config(), 1);
        let client = bind(None).await;
        let connection = client.connect(address, ALPN).await.unwrap();
        let mut reader = open_subscription(&connection, 9).await.unwrap();
        let resync = reader.next_line().await.unwrap().unwrap();
        let value: serde_json::Value = serde_json::from_str(&resync).unwrap();
        assert_eq!(value["seq"], 2);
        assert_eq!(value["event"]["type"], "resync_required");
        assert!(reader.next_line().await.unwrap().is_none());
        let outcome = tokio::time::timeout(Duration::from_secs(2), outcomes.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(outcome.result.unwrap(), SubscriptionOutcome::Terminated);
        server_handle.await.unwrap();
        connection.close(VarInt::from(0u32), b"resync complete");
        client.close().await;
    }

    #[tokio::test]
    async fn slow_subscriber_hits_write_deadline_without_disturbing_healthy_stream() {
        let server = bind(None).await;
        let address = loopback_address(&server);
        let feed = Arc::new(Feed::default());
        for seq in 1..=4 {
            feed.publish(format!(
                "{{\"seq\":{seq},\"scope\":\"plan\",\"id\":\"captain\",\"turn_id\":\"turn-1\",\"ts_ms\":{seq},\"event\":{{\"type\":\"text_delta\",\"delta\":\"{}\"}}}}",
                "x".repeat(8 * 1024)
            ));
        }
        feed.finish(
            "{\"seq\":4,\"scope\":\"plan\",\"id\":\"captain\",\"turn_id\":\"turn-1\",\"ts_ms\":4,\"event\":{\"type\":\"turn_finished\",\"status\":\"completed\"}}"
                .to_owned(),
        );
        let config = SubscriptionConfig {
            write_deadline: Duration::from_millis(150),
            ..test_config()
        };
        let (server_handle, mut outcomes) = spawn_server(server, Arc::clone(&feed), config, 2);
        let client = bind(None).await;

        // A subscriber whose advertised receive window fits only half a frame
        // and which never reads. The server's write blocks and is reset.
        let slow_transport = QuicTransportConfig::builder()
            .stream_receive_window(VarInt::from_u32(4096))
            .build();
        let slow_client = bind(Some(slow_transport)).await;
        let slow = slow_client.connect(address.clone(), ALPN).await.unwrap();
        let _slow_reader = open_subscription(&slow, 0).await.unwrap();

        // A healthy subscriber reads every frame through the terminal marker.
        let healthy = client.connect(address, ALPN).await.unwrap();
        let mut healthy_reader = open_subscription(&healthy, 0).await.unwrap();
        let mut seen = Vec::new();
        while let Some(line) = healthy_reader.next_line().await.unwrap() {
            let value: serde_json::Value = serde_json::from_str(&line).unwrap();
            seen.push((
                value["seq"].as_u64().unwrap(),
                value["event"]["type"].clone(),
            ));
        }
        assert_eq!(seen.len(), 5);
        assert_eq!(seen[0], (1, serde_json::json!("text_delta")));
        assert_eq!(seen[3], (4, serde_json::json!("text_delta")));
        assert_eq!(seen[4], (4, serde_json::json!("turn_finished")));

        let healthy_outcome = tokio::time::timeout(Duration::from_secs(2), outcomes.recv())
            .await
            .unwrap()
            .unwrap();
        let slow_outcome = tokio::time::timeout(Duration::from_secs(2), outcomes.recv())
            .await
            .unwrap()
            .unwrap();
        let all = [&healthy_outcome, &slow_outcome];
        assert!(
            all.iter()
                .any(|outcome| outcome.result.as_ref().unwrap() == &SubscriptionOutcome::Terminated)
        );
        assert!(
            all.iter()
                .any(|outcome| outcome.result.as_ref().unwrap()
                    == &SubscriptionOutcome::SlowConsumer)
        );
        // The poll loop stayed in step with writes instead of queueing the feed.
        assert!(feed.polls() < 20, "poll count {}", feed.polls());

        server_handle.await.unwrap();
        healthy.close(VarInt::from(0u32), b"healthy complete");
        slow.close(VarInt::from(0u32), b"slow complete");
        client.close().await;
        slow_client.close().await;
    }

    #[tokio::test]
    async fn shutdown_cancels_idle_subscription_explicitly() {
        let server = bind(None).await;
        let address = loopback_address(&server);
        let feed = Arc::new(Feed::default());
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let config = test_config();
        let server_task = tokio::spawn(async move {
            let incoming = server.accept().await.unwrap();
            let connection = incoming.await.unwrap();
            let feed = Arc::clone(&feed);
            let result = serve_subscription(&connection, fake_poll(feed), config, async move {
                let _ = shutdown_rx.await;
            })
            .await;
            connection.close(VarInt::from(0u32), b"shutdown");
            server.close().await;
            result
        });
        let client = bind(None).await;
        let connection = client.connect(address, ALPN).await.unwrap();
        let mut reader = open_subscription(&connection, 0).await.unwrap();
        // Give the server a moment to reach the idle poll loop.
        tokio::time::sleep(Duration::from_millis(30)).await;
        shutdown_tx.send(()).unwrap();
        let outcome = tokio::time::timeout(Duration::from_secs(2), server_task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(outcome, SubscriptionOutcome::Shutdown);
        // The cancelled stream ends rather than hanging the client.
        let next = tokio::time::timeout(Duration::from_secs(2), reader.next_line())
            .await
            .unwrap();
        assert!(matches!(next, Err(_) | Ok(None)));
        connection.close(VarInt::from(0u32), b"shutdown complete");
        client.close().await;
    }
}
