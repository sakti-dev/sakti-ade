use super::{
    Live, MAX_CLIENT_MESSAGE_BYTES, MAX_SUBSCRIPTIONS_PER_SOCKET, ReplayOutcome, StreamKey,
    Subscription, WsHub,
};
use axum::{
    Json, Router,
    extract::{
        Path, Query, State,
        ws::{Message, WebSocket, WebSocketUpgrade},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use sakti_protocol::{
    CodemodeWsClientMessage as Command, CodemodeWsEnvelope as Envelope, CodemodeWsEvent as Event,
    ConversationScope, WS_PATH,
};
use std::{collections::HashMap, net::SocketAddr, sync::Arc};
use tokio::{
    sync::{broadcast::error::RecvError, mpsc},
    task::JoinHandle,
};

pub(crate) fn router(hub: WsHub) -> Router {
    Router::new()
        .route(WS_PATH, get(upgrade))
        .route("/v1/chat-stream/{scope}/{id}", get(snapshot))
        .with_state(hub)
}

fn valid_stream_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128 && !id.chars().any(char::is_control)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotQuery {
    before: Option<u64>,
}

async fn snapshot(
    State(hub): State<WsHub>,
    Path((scope, id)): Path<(String, String)>,
    Query(query): Query<SnapshotQuery>,
    headers: HeaderMap,
) -> Response {
    if !origin_allowed(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(scope) = ConversationScope::parse(&scope).filter(|_| valid_stream_id(&id)) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Some(path) = hub.1 else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if query
        .before
        .is_some_and(|value| value == 0 || value > (1_u64 << 53) - 1)
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    match tokio::task::spawn_blocking(move || {
        super::history::snapshot(&path, scope, &id, query.before)
    })
    .await
    {
        Ok(Ok(snapshot)) => ([(header::CACHE_CONTROL, "no-store")], Json(snapshot)).into_response(),
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

fn origin_allowed(headers: &HeaderMap) -> bool {
    // Native clients have no Origin. Browsers may read only from this exact
    // numeric loopback origin; comparing unvalidated DNS names permits rebinding.
    let Some(origin) = headers.get(header::ORIGIN) else {
        return true;
    };
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok());
    headers.get_all(header::ORIGIN).iter().count() == 1
        && headers.get_all(header::HOST).iter().count() == 1
        && host.is_some_and(|h| {
            h.parse::<SocketAddr>().is_ok_and(|a| a.ip().is_loopback())
                && origin.to_str().ok().and_then(|s| s.strip_prefix("http://")) == Some(h)
        })
}

async fn upgrade(State(hub): State<WsHub>, headers: HeaderMap, ws: WebSocketUpgrade) -> Response {
    if !origin_allowed(&headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    ws.max_message_size(MAX_CLIENT_MESSAGE_BYTES)
        .max_frame_size(MAX_CLIENT_MESSAGE_BYTES)
        .on_upgrade(move |socket| handle_socket(socket, hub))
}

struct Forwarder(JoinHandle<()>);

impl Drop for Forwarder {
    fn drop(&mut self) {
        // JoinHandle alone would detach; this also covers upgrade cancellation.
        self.0.abort();
    }
}

// Arc identity distinguishes successive subscriptions to an otherwise identical
// stream. Old frames already admitted into the outbound queue cannot cross an
// unsubscribe/resubscribe barrier.
type Outbound = (Arc<StreamKey>, Envelope);
type Tasks = HashMap<Arc<StreamKey>, Forwarder>;

fn admitted(tasks: &Tasks, key: &Arc<StreamKey>) -> bool {
    tasks
        .get_key_value(key.as_ref())
        .is_some_and(|(active, _)| Arc::ptr_eq(active, key))
}

async fn handle_socket(mut socket: WebSocket, hub: WsHub) {
    let (tx, mut out) = mpsc::channel::<Outbound>(512);
    let mut tasks = Tasks::new();
    loop {
        let result = tokio::select! {
            Some((key, env)) = out.recv() => {
                if admitted(&tasks, &key) {
                    send(&mut socket, &env).await
                } else {
                    Ok(())
                }
            }
            msg = socket.recv() => {
                let Some(Ok(msg)) = msg else { break };
                frame(&mut socket, &mut tasks, &tx, &hub, msg).await
            }
        };
        if result.is_err() {
            break;
        }
    }
}

async fn frame(
    socket: &mut WebSocket,
    tasks: &mut Tasks,
    tx: &mpsc::Sender<Outbound>,
    hub: &WsHub,
    msg: Message,
) -> Result<(), ()> {
    match msg {
        Message::Text(text) => {
            if let Ok(cmd) = serde_json::from_str::<Command>(&text) {
                return command(socket, tasks, tx, hub, cmd).await;
            }
        }
        Message::Binary(_) => {}
        Message::Ping(bytes) => return socket.send(Message::Pong(bytes)).await.map_err(|_| ()),
        Message::Pong(_) => return Ok(()),
        Message::Close(_) => {
            tasks.clear();
            // Tungstenite queued the close reply when it yielded this frame.
            // Its server side flushes and terminates on the next read.
            let _ = socket.recv().await;
            return Err(());
        }
    }
    send(socket, &control(None, 0, resync("invalid_client_message"))).await
}

async fn command(
    socket: &mut WebSocket,
    tasks: &mut Tasks,
    tx: &mpsc::Sender<Outbound>,
    hub: &WsHub,
    cmd: Command,
) -> Result<(), ()> {
    match cmd {
        Command::Ping { ts_ms } => send(socket, &control(None, 0, Event::Pong { ts_ms })).await,
        Command::Unsubscribe { scope, id } => {
            tasks.remove(&StreamKey { scope, id });
            Ok(())
        }
        Command::Subscribe {
            scope,
            id,
            after_seq,
        } => {
            if !valid_stream_id(&id) {
                return send(socket, &control(None, 0, resync("invalid_stream_id"))).await;
            }
            let key = Arc::new(StreamKey { scope, id });
            tasks.remove(key.as_ref());
            if tasks.len() == MAX_SUBSCRIPTIONS_PER_SOCKET {
                let denied = control(Some(&key), 0, resync("subscription_limit"));
                return send(socket, &denied).await;
            }
            let Subscription { replay, head, live } =
                hub.subscribe(scope, key.id.clone(), after_seq);
            match replay {
                ReplayOutcome::Events(events) => {
                    for env in events {
                        send(socket, &env).await?;
                    }
                }
                ReplayOutcome::ResyncRequired { reason } => {
                    send(socket, &control(Some(&key), head, resync(reason))).await?;
                }
            }
            let task = tokio::spawn(forward(key.clone(), live, head, tx.clone()));
            tasks.insert(key, Forwarder(task));
            Ok(())
        }
    }
}

async fn forward(key: Arc<StreamKey>, mut live: Live, mut cursor: u64, tx: mpsc::Sender<Outbound>) {
    loop {
        let env = match live.rx.recv().await {
            Ok(env) => env,
            Err(RecvError::Lagged(skipped)) => {
                // Use the end of the skipped interval, NOT the current head:
                // recv resumes at the oldest retained live frame after this.
                control(
                    Some(&key),
                    cursor + skipped,
                    resync(format!("lagged by {skipped} events")),
                )
            }
            Err(RecvError::Closed) => return,
        };
        cursor = env.seq;
        if tx.send((key.clone(), env)).await.is_err() {
            return;
        }
    }
}

fn resync(reason: impl Into<String>) -> Event {
    Event::ResyncRequired {
        reason: reason.into(),
    }
}

fn control(key: Option<&StreamKey>, seq: u64, event: Event) -> Envelope {
    Envelope {
        seq,
        scope: key.map_or(ConversationScope::Plan, |key| key.scope),
        id: key.map_or_else(String::new, |key| key.id.clone()),
        turn_id: String::new(),
        ts_ms: crate::db::activity::now(),
        event,
    }
}

async fn send(socket: &mut WebSocket, env: &Envelope) -> Result<(), ()> {
    let text = serde_json::to_string(env).map_err(|_| ())?;
    socket
        .send(Message::Text(text.into()))
        .await
        .map_err(|_| ())
}
