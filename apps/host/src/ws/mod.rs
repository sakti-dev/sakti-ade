//! Ephemeral live delivery. SQLite snapshots, not this cache, own durability.
mod history;
mod http;

pub(crate) use http::router;
use sakti_protocol::{CodemodeWsEnvelope, CodemodeWsEvent, ConversationScope};
use std::{
    collections::{HashMap, VecDeque},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::broadcast;

pub(crate) const CHANNEL_CAPACITY: usize = 256;
const REPLAY_CAPACITY: usize = 128;
const MAX_SUBSCRIPTIONS_PER_SOCKET: usize = 32;
const MAX_CLIENT_MESSAGE_BYTES: usize = 16 * 1024;
const SCRIPT_PREVIEW_BYTES: usize = 16 * 1024;
// Keep full rings only for active streams and this many recently idle streams.
// Retiring the ring must NOT retire its sequence watermark within this Host.
const IDLE_RING_LIMIT: usize = 128;

#[derive(Clone, PartialEq, Eq)]
struct StreamKey {
    scope: ConversationScope,
    id: String,
}

impl Hash for StreamKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.scope.as_str().hash(state);
        self.id.hash(state);
    }
}

struct StreamState {
    next_seq: u64,
    replay: VecDeque<CodemodeWsEnvelope>,
    tx: broadcast::Sender<CodemodeWsEnvelope>,
}

#[derive(Default)]
struct Registry {
    streams: HashMap<StreamKey, StreamState>,
    retired: HashMap<StreamKey, u64>,
    idle: VecDeque<StreamKey>,
    history: Option<rusqlite::Connection>,
}

impl Registry {
    fn stream(&mut self, key: &StreamKey, next_seq: u64) -> &mut StreamState {
        let retired = &mut self.retired;
        self.streams
            .entry(key.clone())
            .or_insert_with(|| StreamState {
                next_seq: retired.remove(key).unwrap_or(next_seq),
                replay: VecDeque::new(),
                tx: broadcast::channel(CHANNEL_CAPACITY).0,
            })
    }

    fn forget_idle(&mut self, key: &StreamKey) {
        if let Some(i) = self.idle.iter().position(|k| k == key) {
            self.idle.remove(i);
        }
    }

    fn mark_idle(&mut self, key: &StreamKey) {
        if self.idle.back() == Some(key) {
            return;
        }
        self.forget_idle(key);
        self.idle.push_back(key.clone());
        if self.idle.len() > IDLE_RING_LIMIT {
            let oldest = self.idle.pop_front().expect("nonempty idle cache");
            let stream = self.streams.remove(&oldest).expect("indexed idle stream");
            self.retired.insert(oldest, stream.next_seq);
        }
    }
}

#[derive(Clone)]
pub(crate) struct WsHub(Arc<Mutex<Registry>>, Option<PathBuf>);

pub(crate) struct Subscription {
    replay: ReplayOutcome,
    head: u64,
    live: Live,
}

enum ReplayOutcome {
    Events(Vec<CodemodeWsEnvelope>),
    ResyncRequired { reason: String },
}

struct Live {
    // Fields drop in order: release the receiver before checking receiver_count.
    rx: broadcast::Receiver<CodemodeWsEnvelope>,
    _lease: Lease,
}

struct Lease {
    hub: WsHub,
    key: StreamKey,
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut registry = self.hub.0.lock().expect("WebSocket registry");
        let Some(stream) = registry.streams.get(&self.key) else {
            return;
        };
        if stream.tx.receiver_count() == 0 {
            if stream.replay.is_empty() {
                let next = stream.next_seq;
                // An untrusted client can subscribe to arbitrary unknown IDs.
                // Probes with no publications must leave no permanent metadata.
                registry.streams.remove(&self.key);
                if next > 1 {
                    // A cursor-only lookup must not displace a useful ring.
                    registry.retired.insert(self.key.clone(), next);
                }
            } else {
                registry.mark_idle(&self.key);
            }
        }
    }
}

impl WsHub {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self(Arc::new(Mutex::new(Registry::default())), None)
    }

    #[cfg_attr(test, allow(dead_code))]
    pub(crate) fn with_history(path: &Path) -> rusqlite::Result<Self> {
        let db = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
        )?;
        db.busy_timeout(std::time::Duration::from_millis(250))?;
        db.prepare(
            "SELECT scope,conversation,turn,seq,last_seq,envelope FROM chat_stream_events LIMIT 0",
        )?;
        let registry = Registry {
            history: Some(db),
            ..Registry::default()
        };
        Ok(Self(Arc::new(Mutex::new(registry)), Some(path.to_owned())))
    }

    pub(crate) fn publish(
        &self,
        scope: ConversationScope,
        id: impl Into<String>,
        turn_id: impl Into<String>,
        mut event: CodemodeWsEvent,
    ) -> u64 {
        if let CodemodeWsEvent::ScriptUpdated { script } = &mut event {
            bound_preview(&mut script.code);
            for text in [
                &mut script.console_output,
                &mut script.return_preview,
                &mut script.error_message,
            ]
            .into_iter()
            .flatten()
            {
                bound_preview(text);
            }
        }
        let key = StreamKey {
            scope,
            id: id.into(),
        };
        let turn_id = turn_id.into();
        let mut registry = self.0.lock().expect("WebSocket registry");
        let seq = registry
            .streams
            .get(&key)
            .map(|stream| stream.next_seq)
            .or_else(|| registry.retired.get(&key).copied())
            .or_else(|| {
                registry
                    .history
                    .as_ref()
                    .and_then(|db| history::head(db, scope, &key.id).ok().map(|head| head + 1))
            })
            .unwrap_or(1);
        let env = CodemodeWsEnvelope {
            seq,
            scope,
            id: key.id.clone(),
            turn_id,
            ts_ms: crate::db::activity::now(),
            event,
        };
        if let Some(db) = &registry.history
            && let Err(error) = history::record(db, &env)
        {
            tracing::error!(event = "chat_stream_record_failed", %error);
            return 0;
        }
        let stream = registry.stream(&key, seq);
        stream.next_seq = seq.checked_add(1).expect("WebSocket sequence exhausted");
        if stream.replay.len() == REPLAY_CAPACITY {
            stream.replay.pop_front();
        }
        stream.replay.push_back(env.clone());
        // Broadcast inside the same critical section as replay/seq assignment:
        // concurrent publishers cannot invert frames, nor race replay capture.
        if stream.tx.send(env).is_err() {
            registry.mark_idle(&key);
        }
        seq
    }

    pub(crate) fn subscribe(
        &self,
        scope: ConversationScope,
        id: String,
        after_seq: Option<u64>,
    ) -> Subscription {
        let key = StreamKey { scope, id };
        let mut registry = self.0.lock().expect("WebSocket registry");
        registry.forget_idle(&key);
        let next_seq = registry
            .history
            .as_ref()
            .and_then(|db| history::head(db, scope, &key.id).ok())
            .unwrap_or(0)
            + 1;
        let stream = registry.stream(&key, next_seq);
        let head = stream.next_seq - 1;
        let rx = stream.tx.subscribe();
        let floor = stream.replay.front().map_or(head, |env| env.seq - 1);
        let replay = match after_seq {
            Some(after) if after > head || after < floor => ReplayOutcome::ResyncRequired {
                reason: if after > head {
                    "cursor_ahead"
                } else {
                    "replay_expired"
                }
                .into(),
            },
            Some(after) => ReplayOutcome::Events(
                stream
                    .replay
                    .iter()
                    .filter(|e| e.seq > after)
                    .cloned()
                    .collect(),
            ),
            None => ReplayOutcome::Events(Vec::new()),
        };
        Subscription {
            replay,
            head,
            live: Live {
                rx,
                _lease: Lease {
                    hub: self.clone(),
                    key,
                },
            },
        }
    }

    #[allow(
        dead_code,
        reason = "Wave 2 WebSocket hub; wired into role turn producers in Waves 3-4"
    )]
    pub(crate) fn current_seq(&self, scope: ConversationScope, id: &str) -> u64 {
        let key = StreamKey {
            scope,
            id: id.into(),
        };
        let registry = self.0.lock().expect("WebSocket registry");
        registry
            .streams
            .get(&key)
            .map(|s| s.next_seq)
            .or_else(|| registry.retired.get(&key).copied())
            .unwrap_or(1)
            - 1
    }

    #[allow(
        dead_code,
        reason = "Wave 2 WebSocket hub; wired into role turn producers in Waves 3-4"
    )]
    pub(crate) fn subscriber_count(&self, scope: ConversationScope, id: &str) -> usize {
        let key = StreamKey {
            scope,
            id: id.into(),
        };
        self.0
            .lock()
            .expect("WebSocket registry")
            .streams
            .get(&key)
            .map_or(0, |stream| stream.tx.receiver_count())
    }
}

fn bound_preview(text: &mut String) {
    if text.len() > SCRIPT_PREVIEW_BYTES {
        let suffix = "\n… [preview truncated]";
        let mut end = SCRIPT_PREVIEW_BYTES - suffix.len();
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str(suffix);
    }
}

#[cfg(test)]
pub(crate) mod tests;
