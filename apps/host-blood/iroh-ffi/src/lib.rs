//! Pure Iroh transport FFI library for the Blood Host.
//!
//! Blood owns `main()`, locking, logging, SQLite migrations, scheduling, and
//! every domain operation. This crate exposes a pull-based C ABI over `iroh`
//! QUIC/relay transport so Rust never calls back into Blood threads or loads
//! `libhost_blood.so`.

use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use iroh::{
    Endpoint,
    endpoint::{Connection, ConnectionError, VarInt},
};
use serde::Deserialize;
use tokio::{sync::oneshot, task::JoinSet};

mod bootstrap_contract {
    pub(crate) const ENDPOINT_IDENTITY_FILE: &str = "iroh-identity";
}
mod endpoint_identity;
mod peer_policy;
mod subscription;

use peer_policy::PeerPolicy;

#[doc(hidden)]
pub mod probe_support {
    pub use crate::endpoint_identity::load_or_create as load_or_create_identity;
    pub use crate::peer_policy::trust_root_from_der_file;
}

pub const ALPN: &[u8] = b"sakti/health/1";
pub const SUBSCRIPTION_ALPN: &[u8] = b"sakti/conversation-fixture/1";
const MAX_REQUEST: usize = 64 * 1024;
const MAX_RESPONSE: usize = 1024 * 1024;
const MAX_CONNECTIONS: usize = 16;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const DISPATCH_TIMEOUT: Duration = Duration::from_secs(210);

const EVENT_IDLE: i32 = 0;
const EVENT_REQUEST: i32 = 1;
const EVENT_POLL: i32 = 2;
const EVENT_CLOSED: i32 = -1;

#[derive(Debug, Deserialize)]
struct StartConfig {
    #[serde(default)]
    identity_dir: Option<String>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    allowlist: Option<String>,
    #[serde(default)]
    bind: Option<String>,
    #[serde(default)]
    relay: Option<String>,
}

enum TransportEvent {
    Request {
        id: u64,
        body: Vec<u8>,
    },
    Poll {
        id: u64,
        cursor: [u64; 2],
        body: Vec<u8>,
    },
}

struct PollReply {
    status: i32,
    cursor: [u64; 2],
    body: Vec<u8>,
}

struct Handle {
    stop: Arc<AtomicBool>,
    events: Mutex<Option<mpsc::Receiver<TransportEvent>>>,
    pending_requests: Arc<Mutex<HashMap<u64, oneshot::Sender<Vec<u8>>>>>,
    pending_polls: Arc<Mutex<HashMap<u64, oneshot::Sender<PollReply>>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

fn write_slice(dst: *mut u8, cap: usize, bytes: &[u8]) -> usize {
    if dst.is_null() || cap == 0 || bytes.is_empty() {
        return 0;
    }
    let len = bytes.len().min(cap);
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, len);
    }
    len
}

fn write_err(err_out: *mut u8, err_cap: usize, msg: &str) {
    let _ = write_slice(err_out, err_cap, msg.as_bytes());
}

fn closed_ok(reason: ConnectionError) -> Result<()> {
    match reason {
        ConnectionError::ApplicationClosed(close) if close.error_code == VarInt::from(0u32) => {
            Ok(())
        }
        ConnectionError::LocallyClosed => Ok(()),
        other => Err(anyhow::anyhow!("Iroh connection closed: {other}")),
    }
}

async fn serve_requests(
    connection: Connection,
    next_id: Arc<AtomicU64>,
    tx: mpsc::SyncSender<TransportEvent>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Vec<u8>>>>>,
) -> Result<()> {
    loop {
        let (mut send, mut recv) = match connection.accept_bi().await {
            Ok(stream) => stream,
            Err(reason) => return closed_ok(reason),
        };
        let body = recv
            .read_to_end(MAX_REQUEST)
            .await
            .context("read Iroh request")?;
        let id = next_id.fetch_add(1, Ordering::Relaxed);
        let (reply_tx, reply_rx) = oneshot::channel();
        pending
            .lock()
            .map_err(|_| anyhow::anyhow!("pending request lock poisoned"))?
            .insert(id, reply_tx);
        if tx.send(TransportEvent::Request { id, body }).is_err() {
            let _ = pending.lock().map(|mut m| m.remove(&id));
            return Ok(());
        }
        let reply = match tokio::time::timeout(DISPATCH_TIMEOUT, reply_rx).await {
            Ok(Ok(bytes)) => bytes,
            _ => {
                let _ = pending.lock().map(|mut m| m.remove(&id));
                return Err(anyhow::anyhow!("Blood host request dispatch failed"));
            }
        };
        ensure!(
            (1..=MAX_RESPONSE).contains(&reply.len()),
            "invalid Blood response length {}",
            reply.len()
        );
        send.write_all(&reply).await.context("write Iroh reply")?;
        send.finish()?;
    }
}

async fn serve_subscriptions(
    connection: Connection,
    next_id: Arc<AtomicU64>,
    tx: mpsc::SyncSender<TransportEvent>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<PollReply>>>>,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    let poll = |request: &[u8], state: &mut [u64; 2], output: &mut [u8]| -> Result<i32> {
        let id = next_id.fetch_add(1, Ordering::Relaxed);
        let (reply_tx, reply_rx) = oneshot::channel();
        pending
            .lock()
            .map_err(|_| anyhow::anyhow!("pending poll lock poisoned"))?
            .insert(id, reply_tx);
        if tx
            .send(TransportEvent::Poll {
                id,
                cursor: *state,
                body: request.to_vec(),
            })
            .is_err()
        {
            let _ = pending.lock().map(|mut m| m.remove(&id));
            return Ok(-1);
        }
        let reply = match tokio::task::block_in_place(|| reply_rx.blocking_recv()) {
            Ok(r) => r,
            Err(_) => {
                let _ = pending.lock().map(|mut m| m.remove(&id));
                return Ok(-1);
            }
        };
        *state = reply.cursor;
        if reply.status == 0 || reply.body.is_empty() {
            return Ok(0);
        }
        let len = reply.body.len().min(output.len());
        output[..len].copy_from_slice(&reply.body[..len]);
        if reply.status < 0 {
            Ok(-(len as i32))
        } else {
            Ok(len as i32)
        }
    };
    let shutdown = async move {
        while !stop.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    };
    let _ = subscription::serve_subscription(
        &connection,
        poll,
        subscription::SubscriptionConfig::default(),
        shutdown,
    )
    .await?;
    Ok(())
}

async fn run_accept_loop(
    endpoint: Endpoint,
    policy: Arc<PeerPolicy>,
    stop: Arc<AtomicBool>,
    tx: mpsc::SyncSender<TransportEvent>,
    pending_requests: Arc<Mutex<HashMap<u64, oneshot::Sender<Vec<u8>>>>>,
    pending_polls: Arc<Mutex<HashMap<u64, oneshot::Sender<PollReply>>>>,
) {
    let next_id = Arc::new(AtomicU64::new(1));
    let mut connections = JoinSet::new();
    while !stop.load(Ordering::Relaxed) {
        while let Some(_) = connections.try_join_next() {}
        let incoming = tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(50)) => continue,
            next = endpoint.accept() => match next {
                Some(inc) => inc,
                None => break,
            },
        };
        if connections.len() >= MAX_CONNECTIONS {
            incoming.refuse();
            continue;
        }
        let policy = Arc::clone(&policy);
        let tx = tx.clone();
        let next_id = Arc::clone(&next_id);
        let pending_requests = Arc::clone(&pending_requests);
        let pending_polls = Arc::clone(&pending_polls);
        let stop_conn = Arc::clone(&stop);
        connections.spawn(async move {
            let Ok(Ok(connection)) = tokio::time::timeout(REQUEST_TIMEOUT, incoming).await else {
                return;
            };
            let alpn = connection.alpn().to_vec();
            if policy.admit_connection(&connection).is_err() {
                connection.close(VarInt::from(1u32), b"unauthorized");
                return;
            }
            if alpn == SUBSCRIPTION_ALPN {
                let _ =
                    serve_subscriptions(connection, next_id, tx, pending_polls, stop_conn).await;
            } else {
                let _ = serve_requests(connection, next_id, tx, pending_requests).await;
            }
        });
    }
    connections.abort_all();
    endpoint.close().await;
}

/// Load or create the endpoint identity in `dir_ptr[..dir_len]` and write its
/// EndpointId string into `out_ptr[..out_cap]`.
/// Returns written length (>0), or -1 on error (detail written to `err_ptr`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sakti_iroh_ffi_peer_id(
    dir_ptr: *const u8,
    dir_len: usize,
    out_ptr: *mut u8,
    out_cap: usize,
    err_ptr: *mut u8,
    err_cap: usize,
) -> i32 {
    if dir_ptr.is_null() || dir_len == 0 || out_ptr.is_null() || out_cap == 0 {
        write_err(err_ptr, err_cap, "invalid arguments");
        return -1;
    }
    let dir_bytes = unsafe { std::slice::from_raw_parts(dir_ptr, dir_len) };
    let Ok(dir_str) = std::str::from_utf8(dir_bytes) else {
        write_err(err_ptr, err_cap, "identity dir is not UTF-8");
        return -1;
    };
    let key = match endpoint_identity::load_or_create(Path::new(dir_str)) {
        Ok(k) => k,
        Err(e) => {
            write_err(err_ptr, err_cap, &e.to_string());
            return -1;
        }
    };
    let text = key.public().to_string();
    if text.len() > out_cap {
        write_err(err_ptr, err_cap, "output buffer too small");
        return -1;
    }
    write_slice(out_ptr, out_cap, text.as_bytes()) as i32
}

/// Start the Iroh transport on a dedicated Tokio thread using JSON `cfg_ptr[..cfg_len]`.
/// Writes endpoint startup report JSON into `addr_ptr[..addr_cap]`.
/// Returns opaque handle (>0) on success, or 0 on error (detail written to `err_ptr`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sakti_iroh_ffi_start(
    cfg_ptr: *const u8,
    cfg_len: usize,
    addr_ptr: *mut u8,
    addr_cap: usize,
    err_ptr: *mut u8,
    err_cap: usize,
) -> u64 {
    if cfg_ptr.is_null() || cfg_len == 0 {
        write_err(err_ptr, err_cap, "missing config json");
        return 0;
    }
    let cfg_bytes = unsafe { std::slice::from_raw_parts(cfg_ptr, cfg_len) };
    let cfg: StartConfig = match serde_json::from_slice(cfg_bytes) {
        Ok(c) => c,
        Err(e) => {
            write_err(err_ptr, err_cap, &format!("invalid config json: {e}"));
            return 0;
        }
    };
    let policy = match PeerPolicy::parse(
        cfg.mode.as_deref(),
        cfg.allowlist.as_deref(),
        cfg.bind.as_deref(),
        cfg.relay.as_deref(),
    ) {
        Ok(p) => Arc::new(p),
        Err(e) => {
            write_err(err_ptr, err_cap, &e.to_string());
            return 0;
        }
    };
    let identity = match cfg.identity_dir.as_deref() {
        Some(dir) if !dir.is_empty() => match endpoint_identity::load_or_create(Path::new(dir)) {
            Ok(k) => Some(k),
            Err(e) => {
                write_err(err_ptr, err_cap, &e.to_string());
                return 0;
            }
        },
        _ => None,
    };

    let stop = Arc::new(AtomicBool::new(false));
    let (ev_tx, ev_rx) = mpsc::sync_channel(64);
    let pending_requests: Arc<Mutex<HashMap<u64, oneshot::Sender<Vec<u8>>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let pending_polls: Arc<Mutex<HashMap<u64, oneshot::Sender<PollReply>>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<String>>(1);

    let stop_bg = Arc::clone(&stop);
    let req_bg = Arc::clone(&pending_requests);
    let poll_bg = Arc::clone(&pending_polls);
    let thread = thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                let _ = ready_tx.send(Err(e.into()));
                return;
            }
        };
        rt.block_on(async move {
            let endpoint = match policy
                .bind_endpoint(identity, vec![ALPN.to_vec(), SUBSCRIPTION_ALPN.to_vec()])
                .await
            {
                Ok(ep) => ep,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            if policy.is_relay_only() {
                if let Err(e) = tokio::time::timeout(REQUEST_TIMEOUT, endpoint.online()).await {
                    let _ = ready_tx.send(Err(anyhow::anyhow!("relay registration timeout: {e}")));
                    endpoint.close().await;
                    return;
                }
            }
            let report = match policy.transport_report(&endpoint) {
                Ok(r) => r,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    endpoint.close().await;
                    return;
                }
            };
            let mut startup = serde_json::json!({
                "event": "host_started",
                "endpoint_id": report.endpoint_id.to_string(),
            });
            if let Some(direct) = report.direct {
                startup["address"] = serde_json::json!(direct.to_string());
            }
            if let Some(relay) = report.relay_url {
                startup["relay_url"] = serde_json::json!(relay.to_string());
            }
            let _ = ready_tx.send(Ok(startup.to_string()));
            run_accept_loop(endpoint, policy, stop_bg, ev_tx, req_bg, poll_bg).await;
        });
    });

    match ready_rx.recv() {
        Ok(Ok(addr_json)) => {
            let _ = write_slice(addr_ptr, addr_cap, addr_json.as_bytes());
            let handle = Box::new(Handle {
                stop,
                events: Mutex::new(Some(ev_rx)),
                pending_requests,
                pending_polls,
                thread: Mutex::new(Some(thread)),
            });
            Box::into_raw(handle) as usize as u64
        }
        Ok(Err(e)) => {
            let _ = thread.join();
            write_err(err_ptr, err_cap, &e.to_string());
            0
        }
        Err(_) => {
            let _ = thread.join();
            write_err(err_ptr, err_cap, "iroh transport thread terminated");
            0
        }
    }
}

/// Pull the next transport event.
/// Sets `*kind_out`: `0` = idle/timeout, `1` = request, `2` = subscription poll, `-1` = closed.
/// Returns byte length copied into `body_out` (>= 0), or `-1` on closed/invalid handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sakti_iroh_ffi_next_event(
    handle: u64,
    timeout_ms: u32,
    kind_out: *mut i32,
    id_out: *mut u64,
    cursor_out: *mut u64,
    body_out: *mut u8,
    body_cap: usize,
) -> i32 {
    if handle == 0 || kind_out.is_null() || id_out.is_null() {
        return EVENT_CLOSED;
    }
    let h = unsafe { &*(handle as usize as *const Handle) };
    let Ok(guard) = h.events.lock() else {
        unsafe { *kind_out = EVENT_CLOSED };
        return EVENT_CLOSED;
    };
    let Some(ref rx) = *guard else {
        unsafe { *kind_out = EVENT_CLOSED };
        return EVENT_CLOSED;
    };
    let event = match rx.recv_timeout(Duration::from_millis(u64::from(timeout_ms))) {
        Ok(ev) => ev,
        Err(mpsc::RecvTimeoutError::Timeout) => {
            unsafe { *kind_out = EVENT_IDLE };
            return 0;
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            unsafe { *kind_out = EVENT_CLOSED };
            return EVENT_CLOSED;
        }
    };
    match event {
        TransportEvent::Request { id, body } => {
            unsafe {
                *kind_out = EVENT_REQUEST;
                *id_out = id;
            }
            write_slice(body_out, body_cap, &body) as i32
        }
        TransportEvent::Poll { id, cursor, body } => {
            unsafe {
                *kind_out = EVENT_POLL;
                *id_out = id;
                if !cursor_out.is_null() {
                    *cursor_out.add(0) = cursor[0];
                    *cursor_out.add(1) = cursor[1];
                }
            }
            write_slice(body_out, body_cap, &body) as i32
        }
    }
}

/// Deliver the response bytes for a pending request `id`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sakti_iroh_ffi_reply_request(
    handle: u64,
    id: u64,
    body_ptr: *const u8,
    body_len: usize,
) -> i32 {
    if handle == 0 || (body_len > 0 && body_ptr.is_null()) {
        return -1;
    }
    let h = unsafe { &*(handle as usize as *const Handle) };
    let tx = match h.pending_requests.lock() {
        Ok(mut m) => m.remove(&id),
        Err(_) => return -1,
    };
    let Some(tx) = tx else {
        return -1;
    };
    let body = if body_len == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(body_ptr, body_len) }.to_vec()
    };
    if tx.send(body).is_ok() { 0 } else { -1 }
}

/// Deliver a subscription poll result (`status`: 1=frame, 0=idle, -1=terminal frame).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sakti_iroh_ffi_reply_poll(
    handle: u64,
    id: u64,
    status: i32,
    c0: u64,
    c1: u64,
    body_ptr: *const u8,
    body_len: usize,
) -> i32 {
    if handle == 0 || (body_len > 0 && body_ptr.is_null()) {
        return -1;
    }
    let h = unsafe { &*(handle as usize as *const Handle) };
    let tx = match h.pending_polls.lock() {
        Ok(mut m) => m.remove(&id),
        Err(_) => return -1,
    };
    let Some(tx) = tx else {
        return -1;
    };
    let body = if body_len == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(body_ptr, body_len) }.to_vec()
    };
    if tx
        .send(PollReply {
            status,
            cursor: [c0, c1],
            body,
        })
        .is_ok()
    {
        0
    } else {
        -1
    }
}

/// Stop the Iroh transport and release `handle`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sakti_iroh_ffi_stop(handle: u64) {
    if handle == 0 {
        return;
    }
    let h = unsafe { Box::from_raw(handle as usize as *mut Handle) };
    h.stop.store(true, Ordering::Relaxed);
    if let Ok(mut guard) = h.events.lock() {
        let _ = guard.take();
    }
    if let Ok(mut reqs) = h.pending_requests.lock() {
        reqs.clear();
    }
    if let Ok(mut polls) = h.pending_polls.lock() {
        polls.clear();
    }
    if let Ok(mut guard) = h.thread.lock() {
        if let Some(t) = guard.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::{EndpointAddr, RelayMode, endpoint::presets};

    #[test]
    fn pull_based_ffi_serves_real_iroh_request_and_stops_cleanly() {
        let cfg = r#"{}"#;
        let mut addr_buf = vec![0u8; 4096];
        let mut err_buf = vec![0u8; 1024];
        let handle = unsafe {
            sakti_iroh_ffi_start(
                cfg.as_ptr(),
                cfg.len(),
                addr_buf.as_mut_ptr(),
                addr_buf.len(),
                err_buf.as_mut_ptr(),
                err_buf.len(),
            )
        };
        assert_ne!(
            handle,
            0,
            "start failed: {}",
            String::from_utf8_lossy(&err_buf)
        );
        let addr_len = addr_buf
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(addr_buf.len());
        let addr_json: serde_json::Value = serde_json::from_slice(&addr_buf[..addr_len]).unwrap();
        let endpoint_id: iroh::EndpointId =
            addr_json["endpoint_id"].as_str().unwrap().parse().unwrap();
        let socket: std::net::SocketAddr = addr_json["address"].as_str().unwrap().parse().unwrap();
        let server_addr = EndpointAddr::new(endpoint_id).with_ip_addr(socket);

        let client_thread = thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let client = Endpoint::builder(presets::Minimal)
                    .relay_mode(RelayMode::Disabled)
                    .bind()
                    .await
                    .unwrap();
                let conn = client.connect(server_addr, ALPN).await.unwrap();
                let (mut send, mut recv) = conn.open_bi().await.unwrap();
                send.write_all(b"health").await.unwrap();
                send.finish().unwrap();
                let reply = recv.read_to_end(1024).await.unwrap();
                conn.close(VarInt::from(0u32), b"done");
                client.close().await;
                reply
            })
        });

        let mut kind = 0i32;
        let mut req_id = 0u64;
        let mut cursor = [0u64; 2];
        let mut body = vec![0u8; 4096];
        let len = unsafe {
            sakti_iroh_ffi_next_event(
                handle,
                5000,
                &mut kind,
                &mut req_id,
                cursor.as_mut_ptr(),
                body.as_mut_ptr(),
                body.len(),
            )
        };
        assert_eq!(kind, EVENT_REQUEST);
        assert_eq!(&body[..len as usize], b"health");
        let resp = br#"{"status":"ok"}"#;
        assert_eq!(
            unsafe { sakti_iroh_ffi_reply_request(handle, req_id, resp.as_ptr(), resp.len()) },
            0
        );

        let reply = client_thread.join().unwrap();
        assert_eq!(reply, resp);
        unsafe { sakti_iroh_ffi_stop(handle) };
    }
}
